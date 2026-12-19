/**
 * `@iyowei/rig` 规则注册表与靶向复测/探针裁决原语 (单一事实来源)。
 */
import { RUNTIME_AND_OCI_RULES } from './rules-runtime.ts';
import type {
  ProbeFinding,
  ProbeStatus,
  RigLocale,
  RigProbeId,
  RigRuleMeta,
} from './types.ts';

export const ALL_PROBE_IDS: readonly RigProbeId[] = [
  'container',
  'compose',
  'twelve-factor',
  'stack',
];

export const RIG_RULES: readonly RigRuleMeta[] = [
  // container 探针规则 (镜像构建与安全基线)
  {
    id: 'container:non-root-user',
    probe: 'container',
    defaultSeverity: 'FAIL',
    owner: 'container-file',
    titleZh: '容器进程须使用非 root 用户运行',
    titleEn: 'Container must run as a non-root USER',
    summaryZh: '最终镜像阶段须声明非 root 的 USER 指令，禁止以 root/UID 0 启动',
    summaryEn: 'Final stage must set a non-root USER instead of root/UID 0',
  },
  {
    id: 'container:pinned-base-image',
    probe: 'container',
    defaultSeverity: 'FAIL',
    owner: 'container-file',
    titleZh: '基础镜像须锁定明确版本标签',
    titleEn: 'Base image must pin an explicit tag or digest',
    summaryZh: 'FROM 镜像禁止使用 :latest 或省略版本标签，保证可复现构建',
    summaryEn: 'FROM must avoid :latest or untagged images for reproducibility',
  },
  {
    id: 'container:no-secrets-in-env',
    probe: 'container',
    defaultSeverity: 'FAIL',
    owner: 'container-file',
    titleZh: '镜像内禁止硬编码敏感凭据',
    titleEn: 'Containerfile must not hardcode secrets in ENV/ARG',
    summaryZh: '禁止在 ENV/ARG 中写入非空密码、密钥或令牌字面量',
    summaryEn: 'ENV/ARG must not embed literal passwords, secrets, or tokens',
  },
  {
    id: 'container:exec-form-cmd',
    probe: 'container',
    defaultSeverity: 'FAIL',
    owner: 'container-file',
    titleZh: 'CMD/ENTRYPOINT 须采用 exec 数组形式直达信号',
    titleEn: 'CMD/ENTRYPOINT must use JSON exec form for SIGTERM delivery',
    summaryZh:
      'Shell 形式会由 sh 包装并吞掉 SIGTERM；亦应避免多余的 bun/npm run 包装层',
    summaryEn:
      'Shell form wraps in sh and drops SIGTERM; avoid extra run wrappers',
  },
  {
    id: 'container:ignore-env-files',
    probe: 'container',
    defaultSeverity: 'FAIL',
    owner: 'container-file',
    titleZh: '镜像构建忽略清单须排除 .env* 与 .git',
    titleEn: 'Container ignore file must exclude .env* and .git',
    summaryZh:
      '存在 .containerignore/.dockerignore 且覆盖 .env*（含 .env.production）与 .git',
    summaryEn:
      '.containerignore/.dockerignore must block all .env* files and .git',
  },
  {
    id: 'container:minimal-copy',
    probe: 'container',
    defaultSeverity: 'WARN',
    owner: 'container-file',
    titleZh: '生产镜像应采用最小文件拷贝面',
    titleEn: 'Production image should copy only runtime artifacts',
    summaryZh:
      '优先精确 COPY 运行时目录而非 COPY . .，减少攻击面并提升层缓存命中',
    summaryEn:
      'Prefer explicit runtime COPY paths over COPY . . for smaller surface',
  },
  {
    id: 'container:clean-pkg-cache',
    probe: 'container',
    defaultSeverity: 'WARN',
    owner: 'container-file',
    titleZh: '镜像构建阶段应清理包管理器缓存',
    titleEn: 'Image build steps should avoid retaining package caches',
    summaryZh: '使用 apk --no-cache / 清理 apt 列表或 bun 缓存以缩减镜像体积',
    summaryEn:
      'Use apk --no-cache and clean apt/bun caches in the same RUN layer',
  },
  {
    id: 'container:release-metadata',
    probe: 'container',
    defaultSeverity: 'WARN',
    owner: 'container-file',
    titleZh: '建议构建期注入版本追踪元信息 (APP_RELEASE / OCI label)',
    titleEn: 'Inject release metadata (APP_RELEASE or OCI revision label)',
    summaryZh:
      '遵循 12-Factor Factor V，通过 ARG 注入提交号或发布版本便于排障与上报',
    summaryEn:
      'Pass release SHA via ARG/LABEL for Factor V build-release traceability',
  },
  // compose 探针规则 (编排运行态约束与容器加固)
  {
    id: 'compose:read-only-rootfs',
    probe: 'compose',
    defaultSeverity: 'WARN',
    owner: 'compose-config',
    titleZh: '无状态服务建议开启只读根文件系统 (read_only: true)',
    titleEn: 'Stateless services should enable read_only: true rootfs',
    summaryZh: '配合 tmpfs /tmp 限制运行期写盘攻击面，确需写盘服务可声明豁免',
    summaryEn:
      'Pair read_only: true with tmpfs /tmp; waive if disk writes are required',
  },
  {
    id: 'compose:cap-drop-all',
    probe: 'compose',
    defaultSeverity: 'FAIL',
    owner: 'compose-config',
    titleZh: '编排服务须移除全部 Linux Capabilities (cap_drop: [ALL])',
    titleEn: 'Compose service must drop all Linux capabilities (cap_drop: ALL)',
    summaryZh: '按最小权限原则声明 cap_drop: [ALL]，仅按需追加单条能力',
    summaryEn:
      'Declare cap_drop: [ALL] and only add specific capabilities if needed',
  },
  {
    id: 'compose:no-new-privileges',
    probe: 'compose',
    defaultSeverity: 'FAIL',
    owner: 'compose-config',
    titleZh: '编排服务须启用 no-new-privileges:true',
    titleEn: 'Compose service must enable security_opt no-new-privileges:true',
    summaryZh: '禁止容器内进程经 setuid/setgid 提权',
    summaryEn:
      'Prevent privilege escalation via setuid/setgid binaries inside container',
  },
  {
    id: 'compose:init-pid1',
    probe: 'compose',
    defaultSeverity: 'WARN',
    owner: 'compose-config',
    titleZh: '编排服务建议启用 init: true 托管 PID 1',
    titleEn:
      'Compose service should set init: true for PID 1 signal & zombie handling',
    summaryZh: '避免僵尸进程累积并确保 SIGTERM 正确转发',
    summaryEn: 'Reap zombie processes and ensure proper SIGTERM forwarding',
  },
  {
    id: 'compose:resource-limits',
    probe: 'compose',
    defaultSeverity: 'FAIL',
    owner: 'compose-config',
    titleZh: '编排服务须设置 CPU 与内存上限',
    titleEn: 'Compose service must define CPU and memory limits',
    summaryZh:
      '声明 cpus 与 mem_limit（或 deploy.resources.limits）防止单服务拖垮宿主机',
    summaryEn:
      'Set cpus and mem_limit (or deploy limits) to bound resource blast radius',
  },
  {
    id: 'compose:stop-grace-period',
    probe: 'compose',
    defaultSeverity: 'WARN',
    owner: 'compose-config',
    titleZh: '编排服务应显式声明 stop_grace_period',
    titleEn: 'Compose service should declare an explicit stop_grace_period',
    summaryZh: '与应用内优雅停机超时匹配，保障滚动更新在途请求排空',
    summaryEn:
      'Match container stop grace period with app graceful drain timeout',
  },
  {
    id: 'compose:healthcheck',
    probe: 'compose',
    defaultSeverity: 'FAIL',
    owner: 'compose-config',
    titleZh: '编排服务须配置健康检查 (healthcheck)',
    titleEn: 'Compose service must configure a healthcheck',
    summaryZh: '提供确定性存活探测并避免过密探测间隔造成空载唤醒开销',
    summaryEn:
      'Configure a deterministic healthcheck with a sensible probe interval',
  },
  {
    id: 'compose:logging-driver',
    probe: 'compose',
    defaultSeverity: 'WARN',
    owner: 'compose-config',
    titleZh: '编排服务应配置容器日志驱动轮转且避免重复落盘',
    titleEn:
      'Compose service should configure log rotation and prefer stdout/stderr',
    summaryZh:
      '配置 logging max-size/max-file，并遵循 12-Factor 避免应用内重复写盘卷',
    summaryEn:
      'Set logging max-size/max-file and avoid duplicate in-app file log volumes',
  },
  {
    id: 'compose:no-hardcoded-secrets',
    probe: 'compose',
    defaultSeverity: 'FAIL',
    owner: 'compose-config',
    titleZh: '编排文件环境变量禁止硬编码明文密钥',
    titleEn: 'Compose environment must not hardcode plaintext secrets',
    summaryZh: '敏感凭据须使用 ${VAR} 占位或 env_file 注入，严禁明文入库',
    summaryEn:
      'Inject secrets via ${VAR} or env_file rather than plaintext literals',
  },

  // twelve-factor 探针规则 (跨技术栈 12-Factor 与运行态实证)
  {
    id: '12f:lockfile-present',
    probe: 'twelve-factor',
    defaultSeverity: 'FAIL',
    owner: 'app-code',
    titleZh: '仓库须提交确定性依赖锁文件 (Factor II)',
    titleEn:
      'Repository must commit a deterministic dependency lockfile (Factor II)',
    summaryZh:
      '存在 bun.lock / package-lock.json / pnpm-lock.yaml / go.sum / Cargo.lock / uv.lock 等',
    summaryEn:
      'Commit bun.lock, package-lock.json, go.sum, Cargo.lock, uv.lock, etc.',
  },
  {
    id: '12f:gitignore-env-secrets',
    probe: 'twelve-factor',
    defaultSeverity: 'FAIL',
    owner: 'app-code',
    titleZh: '.gitignore 须忽略本地敏感 .env 文件 (Factor III)',
    titleEn: '.gitignore must exclude local secret .env files (Factor III)',
    summaryZh: '防止含真实凭据的 .env / .env.*.local 误提交至版本库',
    summaryEn: 'Prevent accidental commits of .env / .env.*.local credentials',
  },
  {
    id: '12f:graceful-sigterm',
    probe: 'twelve-factor',
    defaultSeverity: 'FAIL',
    owner: 'app-code',
    titleZh: '服务端入口须监听 SIGTERM 实现优雅关停 (Factor IX)',
    titleEn:
      'Server entrypoint must handle SIGTERM for graceful shutdown (Factor IX)',
    summaryZh: '捕获 SIGTERM 停止接收新请求并排空在途连接与关闭底层连接池',
    summaryEn:
      'Trap SIGTERM to drain in-flight requests and close DB/cache pools',
  },
  {
    id: '12f:stdout-structured-logs',
    probe: 'twelve-factor',
    defaultSeverity: 'WARN',
    owner: 'app-code',
    titleZh: '容器生产日志应默认走 stdout/stderr 结构化输出 (Factor XI)',
    titleEn:
      'Production container logs should default to structured stdout/stderr (Factor XI)',
    summaryZh:
      '支持 JSON 结构化日志且默认关闭应用内文件落盘，由容器运行时统一采集轮转',
    summaryEn:
      'Prefer structured JSON logs on stdout/stderr with LOG_TO_FILE=false by default',
  },
  {
    id: '12f:runtime-readonly-boot',
    probe: 'twelve-factor',
    defaultSeverity: 'FAIL',
    owner: 'container-file',
    titleZh: '运行态实测：只读容器与最小权限下可正常启动',
    titleEn:
      'Runtime check: image boots cleanly under read-only rootfs and cap-drop ALL',
    summaryZh: '启用 --runtime 时真实拉起只读容器并验证进程存活',
    summaryEn:
      'Boots built image with --read-only --cap-drop ALL --init when --runtime is set',
  },
  {
    id: '12f:runtime-json-stdout',
    probe: 'twelve-factor',
    defaultSeverity: 'WARN',
    owner: 'app-code',
    titleZh: '运行态实测：容器标准输出须为无 ANSI 的单行 NDJSON',
    titleEn:
      'Runtime check: container stdout/stderr emits ANSI-free single-line NDJSON',
    summaryZh: '启用 --runtime 时校验容器日志可被直接 JSON.parse',
    summaryEn:
      'Verifies container logs parse as single-line JSON without ANSI codes',
  },
  {
    id: '12f:runtime-sigterm-exit0',
    probe: 'twelve-factor',
    defaultSeverity: 'FAIL',
    owner: 'app-code',
    titleZh: '运行态实测：收到 SIGTERM 须在宽限期内以退出码 0 优雅退出',
    titleEn:
      'Runtime check: container exits with code 0 on SIGTERM within grace period',
    summaryZh: '启用 --runtime 时发送 stop 信号并核验退出码为 0',
    summaryEn:
      'Sends SIGTERM via container stop and verifies clean exit code 0',
  },
  // stack 探针规则 (按技术栈指纹自动激活)
  {
    id: 'stack:bun:serve-graceful-stop',
    probe: 'stack',
    stack: 'bun-ts',
    defaultSeverity: 'WARN',
    owner: 'app-code',
    titleZh: 'Bun.serve 优雅关闭应使用 server.stop(false) 排空在途请求',
    titleEn:
      'Bun.serve shutdown should use server.stop(false) to drain in-flight requests',
    summaryZh: 'server.stop(true) 会立刻强断活跃连接，滚动更新期易导致 502',
    summaryEn:
      'server.stop(true) forcefully aborts active sockets during rolling updates',
  },
  {
    id: 'stack:bun:redis-finite-reconnect',
    probe: 'stack',
    stack: 'bun-ts',
    defaultSeverity: 'FAIL',
    owner: 'app-code',
    titleZh: 'Bun.RedisClient 避免依赖内建有限重连 (autoReconnect: true)',
    titleEn:
      'Avoid relying on Bun.RedisClient built-in finite autoReconnect: true',
    summaryZh:
      'Bun.RedisClient 默认重连次数有限，长时断连耗尽后会永久失联，应自管无限重连或冷却重建',
    summaryEn:
      'Built-in autoReconnect stops after maxRetries; use self-healing reconnect/rebuild',
  },
  {
    id: 'stack:node:mongoose-timeouts',
    probe: 'stack',
    stack: 'node-ts',
    defaultSeverity: 'WARN',
    owner: 'app-code',
    titleZh: 'Mongoose 连接应显式配置超时、心跳与禁用生产 autoIndex',
    titleEn:
      'Mongoose connections should set explicit timeouts, heartbeat, and autoIndex: false',
    summaryZh:
      '配置 serverSelectionTimeoutMS / socketTimeoutMS / bufferTimeoutMS / heartbeatFrequencyMS',
    summaryEn:
      'Configure serverSelectionTimeoutMS, socketTimeoutMS, bufferTimeoutMS, heartbeatFrequencyMS',
  },
  {
    id: 'stack:node:pinned-deps',
    probe: 'stack',
    stack: 'node-ts',
    defaultSeverity: 'FAIL',
    owner: 'app-code',
    titleZh: 'package.json 依赖禁止使用 * / latest 等漂移版本范围',
    titleEn: 'package.json dependencies must not use wildcard * or latest',
    summaryZh: '防止跨构建拉取破坏性版本导致线上行为漂移',
    summaryEn: 'Avoid floating * or latest specifiers in dependencies',
  },
  {
    id: 'stack:node:no-hotpath-console',
    probe: 'stack',
    stack: 'node-ts',
    defaultSeverity: 'WARN',
    owner: 'app-code',
    titleZh: '服务端运行时源码避免直接使用未受控的 console.log',
    titleEn: 'Server runtime source should avoid raw console.log',
    summaryZh: '统一经分级结构化日志器输出，避免生产日志无级别无格式污染',
    summaryEn:
      'Route server logs through a structured, leveled logger instead of raw console.log',
  },
  {
    id: 'stack:go:http-server-timeouts',
    probe: 'stack',
    stack: 'go',
    defaultSeverity: 'FAIL',
    owner: 'app-code',
    titleZh:
      'Go HTTP 服务须设置 ReadHeaderTimeout/IdleTimeout，禁用裸 ListenAndServe',
    titleEn:
      'Go HTTP servers must configure timeouts instead of bare http.ListenAndServe',
    summaryZh:
      '默认 http.ListenAndServe 无超时限制，易受慢速连接耗尽文件描述符',
    summaryEn:
      'Bare http.ListenAndServe has no timeouts and is vulnerable to slowloris exhaustion',
  },
  {
    id: 'stack:go:signal-context',
    probe: 'stack',
    stack: 'go',
    defaultSeverity: 'WARN',
    owner: 'app-code',
    titleZh: 'Go 服务应使用 signal.NotifyContext / signal.Notify 驱动优雅关停',
    titleEn:
      'Go services should wire signal.NotifyContext or signal.Notify for shutdown',
    summaryZh: '配合 Server.Shutdown 排空在途请求',
    summaryEn: 'Pair OS signal handling with http.Server.Shutdown',
  },
  {
    id: 'stack:rust:release-profile',
    probe: 'stack',
    stack: 'rust',
    defaultSeverity: 'WARN',
    owner: 'app-code',
    titleZh: 'Rust 生产构建建议在 Cargo.toml 配置 [profile.release] 裁剪与优化',
    titleEn:
      'Rust Cargo.toml should configure [profile.release] optimization/strip',
    summaryZh: '启用 strip 或 LTO 减小容器镜像体积并提升运行性能',
    summaryEn:
      'Configure strip or LTO under [profile.release] for lean container binaries',
  },
  {
    id: 'stack:python:unbuffered-io',
    probe: 'stack',
    stack: 'python',
    defaultSeverity: 'WARN',
    owner: 'container-file',
    titleZh: 'Python 容器服务应启用 PYTHONUNBUFFERED=1 确保实时日志刷新',
    titleEn: 'Python containerized services should set PYTHONUNBUFFERED=1',
    summaryZh: '防止容器缓冲 stdout 导致崩溃前关键日志丢失',
    summaryEn: 'Avoid buffered stdout hiding crash logs in containers',
  },
  ...RUNTIME_AND_OCI_RULES,
];

const RULE_BY_ID = new Map<string, RigRuleMeta>(
  RIG_RULES.map((rule) => [rule.id, rule]),
);

export function getRuleMeta(ruleId: string): RigRuleMeta | undefined {
  return RULE_BY_ID.get(ruleId);
}

export function listRules(probe?: RigProbeId): readonly RigRuleMeta[] {
  if (probe === undefined) return RIG_RULES;
  return RIG_RULES.filter((r) => r.probe === probe);
}

export function pickText(locale: RigLocale, zh: string, en: string): string {
  return locale === 'en' ? en : zh;
}

export function getRuleTitle(ruleId: string, locale: RigLocale): string {
  const meta = RULE_BY_ID.get(ruleId);
  if (!meta) return ruleId;
  return locale === 'en' ? meta.titleEn : meta.titleZh;
}

export function buildReproCommand(probe: RigProbeId, ruleId: string): string {
  return `rig --only ${probe} --rule ${ruleId} --strict`;
}

export function computeProbeStatus(
  findings: readonly ProbeFinding[],
): ProbeStatus {
  if (findings.length === 0) return 'SKIP';
  if (findings.some((f) => f.status === 'FAIL')) return 'FAIL';
  if (findings.some((f) => f.status === 'WARN')) return 'WARN';
  if (findings.some((f) => f.status === 'PASS')) return 'PASS';
  if (findings.some((f) => f.status === 'WAIVED')) return 'WAIVED';
  return 'SKIP';
}
