/**
 * `compose` 探针：审查仓内与外部 infra Compose 编排的运行期安全加固与可靠性基线。
 */
import { isInsideDir, safeReadText, toPosixRelPath } from './fs-scan.ts';
import { type ComposeServiceBlock, parseComposeServices } from './parsers.ts';
import {
  buildReproCommand,
  computeProbeStatus,
  getRuleTitle,
  pickText,
} from './rules.ts';
import type {
  ProbeFinding,
  ProbeResult,
  RigFindingOwner,
  RigLocale,
} from './types.ts';

const SECRET_ENV_KEY_RE =
  /(?:^|_)(?:PASSWORD|PASS|SECRET|TOKEN|API_KEY|PRIVATE_KEY|ACCESS_KEY|MONGO_URI|REDIS_URL|DATABASE_URL)(?:$|_)/i;

function isPlaceholderOrEnvRef(val: string | null): boolean {
  if (val === null || val === '') return true;
  if (/\$\{[^}]+\}/.test(val)) return true;
  return /^(?:change[_-]?me|replace[_-]?me|example|dummy)/i.test(val);
}

function shouldRun(
  ruleId: string,
  allowedRules?: ReadonlySet<string>,
): boolean {
  return allowedRules === undefined || allowedRules.has(ruleId);
}

function evaluateService(input: {
  readonly svc: ComposeServiceBlock;
  readonly relFile: string;
  readonly owner: RigFindingOwner;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
}): ProbeFinding[] {
  const { svc, relFile, owner, locale, allowedRules } = input;
  const out: ProbeFinding[] = [];

  const push = (
    id: string,
    status: 'PASS' | 'WARN' | 'FAIL',
    detail: string,
    line = svc.line,
  ): void => {
    out.push({
      id,
      probe: 'compose',
      status,
      title: getRuleTitle(id, locale),
      detail: `[${svc.name}] ${detail}`,
      file: relFile,
      line,
      service: svc.name,
      owner,
      repro: buildReproCommand('compose', id),
    });
  };

  if (shouldRun('compose:read-only-rootfs', allowedRules)) {
    const detail = svc.readOnly
      ? pickText(
          locale,
          `已启用 read_only: true（${svc.tmpfs.length} 个 tmpfs 挂载）`,
          `read_only: true (${svc.tmpfs.length} tmpfs mount(s))`,
        )
      : pickText(
          locale,
          '未启用 read_only: true（无状态服务建议配合 tmpfs /tmp 开启）',
          'Missing read_only: true (pair with tmpfs /tmp for stateless services)',
        );
    push('compose:read-only-rootfs', svc.readOnly ? 'PASS' : 'WARN', detail);
  }

  if (shouldRun('compose:cap-drop-all', allowedRules)) {
    const hasAll = svc.capDrop.some((c) => c.toUpperCase() === 'ALL');
    push(
      'compose:cap-drop-all',
      hasAll ? 'PASS' : 'FAIL',
      hasAll
        ? 'cap_drop: [ALL]'
        : pickText(locale, '缺少 cap_drop: [ALL]', 'Missing cap_drop: [ALL]'),
    );
  }

  if (shouldRun('compose:no-new-privileges', allowedRules)) {
    const hasNoNew = svc.securityOpt.some((o) =>
      /^no-new-privileges(?::true)?$/i.test(o.trim()),
    );
    push(
      'compose:no-new-privileges',
      hasNoNew ? 'PASS' : 'FAIL',
      hasNoNew
        ? 'security_opt: no-new-privileges:true'
        : pickText(
            locale,
            '缺少 security_opt: no-new-privileges:true',
            'Missing security_opt: no-new-privileges:true',
          ),
    );
  }

  if (shouldRun('compose:init-pid1', allowedRules)) {
    push(
      'compose:init-pid1',
      svc.init ? 'PASS' : 'WARN',
      svc.init
        ? 'init: true'
        : pickText(
            locale,
            '未设置 init: true（建议开启以托管信号转发与回收僵尸进程）',
            'Missing init: true (PID 1 signal forwarding & zombie reaping)',
          ),
    );
  }

  if (shouldRun('compose:resource-limits', allowedRules)) {
    const missing: string[] = [];
    if (svc.cpus === null) missing.push('cpus');
    if (svc.memLimit === null) missing.push('mem_limit/memory');
    push(
      'compose:resource-limits',
      missing.length === 0 ? 'PASS' : 'FAIL',
      missing.length === 0
        ? `cpus=${svc.cpus} mem=${svc.memLimit}`
        : pickText(
            locale,
            `缺少资源上限配置: ${missing.join(', ')}`,
            `Missing resource limit(s): ${missing.join(', ')}`,
          ),
    );
  }

  if (shouldRun('compose:stop-grace-period', allowedRules)) {
    push(
      'compose:stop-grace-period',
      svc.stopGracePeriod !== null ? 'PASS' : 'WARN',
      svc.stopGracePeriod !== null
        ? `stop_grace_period: ${svc.stopGracePeriod}`
        : pickText(
            locale,
            '未显式声明 stop_grace_period',
            'Missing explicit stop_grace_period',
          ),
    );
  }

  if (shouldRun('compose:healthcheck', allowedRules)) {
    let status: 'PASS' | 'WARN' | 'FAIL' = 'PASS';
    let detail = pickText(
      locale,
      '已配置 healthcheck',
      'healthcheck configured',
    );
    if (!svc.hasHealthcheck) {
      status = 'FAIL';
      detail = pickText(
        locale,
        '缺少 healthcheck 配置',
        'Missing healthcheck block',
      );
    } else if (
      svc.healthcheckIntervalSec !== null &&
      svc.healthcheckIntervalSec < 15
    ) {
      status = 'WARN';
      detail = pickText(
        locale,
        `healthcheck 间隔过密（${svc.healthcheckIntervalSec}s），建议 >= 15s`,
        `healthcheck interval (${svc.healthcheckIntervalSec}s) is aggressive; consider >= 15s`,
      );
    }
    push('compose:healthcheck', status, detail);
  }

  if (shouldRun('compose:logging-driver', allowedRules)) {
    const fileLogEnabled = svc.environment.some(
      (e) =>
        e.key === 'LOG_TO_FILE' &&
        e.value !== null &&
        /(?:^|:-)true\}?$/i.test(e.value),
    );
    const hasLogsVolume = svc.volumes.some((v) => /\/logs\b/i.test(v));
    let status: 'PASS' | 'WARN' = 'PASS';
    let detail = pickText(
      locale,
      '已配置容器日志驱动轮转且未重复写盘',
      'Container log driver rotation configured',
    );
    if (!svc.hasLoggingDriver || !svc.hasLoggingRotation) {
      status = 'WARN';
      detail = pickText(
        locale,
        '缺少 logging 日志轮转上限（max-size / max-file）',
        'Missing logging rotation options (max-size / max-file)',
      );
    } else if (fileLogEnabled || hasLogsVolume) {
      status = 'WARN';
      detail = pickText(
        locale,
        '容器内同时启用了应用写盘日志卷与容器日志驱动，建议遵循 12-Factor 仅输出至标准流',
        'App-side file logging enabled alongside container log driver (double writes)',
      );
    }
    push('compose:logging-driver', status, detail);
  }

  if (shouldRun('compose:no-hardcoded-secrets', allowedRules)) {
    const leaked = svc.environment.filter(
      (e) => SECRET_ENV_KEY_RE.test(e.key) && !isPlaceholderOrEnvRef(e.value),
    );
    const keys = leaked.map((l) => l.key).join(', ');
    push(
      'compose:no-hardcoded-secrets',
      leaked.length === 0 ? 'PASS' : 'FAIL',
      leaked.length === 0
        ? pickText(
            locale,
            '环境变量未检出明文凭据',
            'No plaintext secret literals in environment',
          )
        : pickText(
            locale,
            `环境变量疑似明文硬编码密钥: ${keys}`,
            `Hardcoded secret(s) in environment: ${keys}`,
          ),
      leaked[0]?.line ?? svc.line,
    );
  }

  return out;
}

export function runComposeProbe(input: {
  readonly targetDir: string;
  readonly composeFiles: readonly string[];
  readonly serviceFilter?: string;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly now: () => number;
}): ProbeResult {
  const startedAt = input.now();
  const { targetDir, composeFiles, serviceFilter, locale, allowedRules } =
    input;

  if (composeFiles.length === 0) {
    return {
      id: 'compose',
      status: 'SKIP',
      durationMs: Math.max(0, input.now() - startedAt),
      metrics: { files: 0, services: 0 },
      findings: [],
      evidence: {},
      reason: pickText(
        locale,
        '未检测到 compose.yaml（跨仓编排可通过 --compose <路径> 指定）',
        'No compose.yaml / docker-compose.yml found (pass --compose <path> for external infra)',
      ),
    };
  }

  const findings: ProbeFinding[] = [];
  const auditedServices: string[] = [];
  const auditedFiles: string[] = [];

  for (const absFile of composeFiles) {
    const content = safeReadText(absFile);
    if (content === null) continue;
    const inRepo = isInsideDir(targetDir, absFile);
    const relFile = inRepo ? toPosixRelPath(targetDir, absFile) : absFile;
    const owner: RigFindingOwner = inRepo ? 'compose-config' : 'infra-repo';
    auditedFiles.push(relFile);

    const parsedServices = parseComposeServices(content);
    const selected = serviceFilter
      ? parsedServices.filter((s) => s.name === serviceFilter)
      : parsedServices;

    for (const svc of selected) {
      auditedServices.push(`${relFile}:${svc.name}`);
      findings.push(
        ...evaluateService({ svc, relFile, owner, locale, allowedRules }),
      );
    }
  }

  const emptyReason = pickText(
    locale,
    `未匹配到待检服务${serviceFilter ? `（--service ${serviceFilter}）` : ''}`,
    `No matching services found${serviceFilter ? ` for --service ${serviceFilter}` : ''}`,
  );

  return {
    id: 'compose',
    status: computeProbeStatus(findings),
    durationMs: Math.max(0, input.now() - startedAt),
    metrics: {
      files: auditedFiles.length,
      services: auditedServices.length,
      checks: findings.length,
    },
    findings,
    evidence: {
      files: auditedFiles,
      services: auditedServices,
    },
    ...(auditedServices.length === 0 ? { reason: emptyReason } : {}),
  };
}
