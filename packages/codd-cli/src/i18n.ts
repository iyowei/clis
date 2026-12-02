/**
 * `@iyowei/codd-cli` 语言上下文与公式/警告/错误英文化映射层:
 * 保持 `@iyowei/codd` API 主包产出契约零改动, 在 CLI 与交互向导层按当前 `locale` 切换 Apple HIG 级英文界面。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import type { FormulaStep } from '@iyowei/codd';

let currentLocale: Locale = 'zh';

export function getCoddLocale(): Locale {
  return currentLocale;
}

export function setCoddLocale(locale: Locale): void {
  currentLocale = locale;
}

export function ct<T>(zh: T, en: T): T {
  return t(currentLocale, zh, en);
}

export function localizeHardwareSummary(
  summary: string,
  locale: Locale = currentLocale,
): string {
  if (locale === 'zh') return summary;
  return summary
    .replace(/\s*核\s*/g, ' Cores ')
    .replace(/\s*内存\s*/g, ' RAM ')
    .replace(/\s*硬盘\s*/g, ' Disk ')
    .replace('读写均衡', 'Balanced')
    .replace('高频写入', 'Write-Heavy')
    .replace('高频读取', 'Read-Heavy')
    .replace(/\s{2,}/g, ' ')
    .trim();
}

export function localizeFormulaStep(
  step: FormulaStep,
  locale: Locale = currentLocale,
): FormulaStep {
  if (locale === 'zh') return step;
  switch (step.key) {
    case 'WT_CACHE_GB':
      return {
        ...step,
        label: 'WiredTiger Cache',
        plainReason:
          'Reserves headroom for OS page cache, sorting, and client connections',
      };
    case 'MEMORY_RESERVATION':
      return {
        ...step,
        label: 'Container Memory',
        plainReason: `Elastic memory usage capped safely at ${step.value}`,
      };
    case 'maxIncomingConnections':
      return {
        ...step,
        label: 'Max Connections',
        value: step.value.replace(/\s*个$/, ''),
        plainReason:
          'Derived from non-cache RAM headroom to prevent OOM under load',
      };
    case 'oplogSizeMB':
      return {
        ...step,
        label: 'Oplog Window',
        plainReason:
          'Supports multi-document transactions and replica catch-up',
      };
    case 'blockCompressor': {
      const codec = step.value.split(/\s+/)[0] ?? 'zstd';
      return {
        ...step,
        label: 'Compression',
        value: `${codec} enabled`,
        plainReason:
          codec === 'snappy'
            ? 'Low-CPU Snappy compression preserves write throughput & latency'
            : 'Zstd block & network compression saves ~70% storage and bandwidth',
      };
    }
    case 'ulimit / grace / slowOp':
      return {
        ...step,
        label: 'Limits & Grace',
        plainReason:
          'Raises nofile >= 65536 and grants safe checkpoint flush time on stop',
      };
    default:
      return step;
  }
}

export function localizeCoddWarning(
  warning: string,
  locale: Locale = currentLocale,
): string {
  if (locale === 'zh') return warning;
  const connMatch =
    /预期连接数\s+(\d+)\s+超出当前\s+(\S+)\s+内存的承受上限.*限制为\s+(\d+)/.exec(
      warning,
    );
  if (connMatch !== null) {
    return `Requested ${connMatch[1]} connections exceeds safe RAM ceiling (${connMatch[2]}): capped at ${connMatch[3]} connections`;
  }
  const lowMemMatch = /当前仅分配了\s+(\S+)\s+GB\s+内存/.exec(warning);
  if (lowMemMatch !== null) {
    return `Only ${lowMemMatch[1]} GB RAM allocated (< 2 GB recommended): heavy sorts or >50 connections may risk OOM`;
  }
  return warning;
}

const CODD_ERROR_RULES: ReadonlyArray<readonly [RegExp, string]> = [
  [
    /^找不到清单文件\s+([^,]+),.*$/,
    "Manifest file not found: $1. Run 'codd wizard' for the interactive wizard, 'codd init' to export templates, or pass a manifest object.",
  ],
  [
    /^解析 JSON 清单文件失败 \(([^)]+)\):\s*(.*)$/,
    'Failed to parse JSON manifest ($1): $2',
  ],
  [
    /^检测到并发写锁\s+([^,]+),.*$/,
    'Concurrent write lock detected at $1; another codd process may be running (remove the lock file manually if stale).',
  ],
  [
    /^状态文件\s+(\S+)\s+损坏 \(不是合法 JSON\):\s*(.*)$/,
    'Corrupted state file $1 (invalid JSON): $2',
  ],
  [
    /^状态文件\s+(\S+)\s+损坏 \(顶层应为 JSON 对象\)$/,
    'Corrupted state file $1 (top level must be a JSON object)',
  ],
  [
    /^状态文件\s+(\S+)\s+字段 '([^']+)' 格式非法或已被篡改.*$/,
    "State file $1 field '$2' is invalid or tampered; refused to load",
  ],
  [
    /^找不到 codd 模板资产目录 \(已检查 ([^)]+)\).*$/,
    "Template assets directory not found (checked $1); reinstall @iyowei/codd or run 'bun run build'",
  ],
  [
    /^当前 Bun 版本 \(([^)]+)\) 不满足引擎要求 \(([^)]+)\).*$/,
    "Current Bun version ($1) does not satisfy engine requirement ($2); run 'bun upgrade'",
  ],
  [
    /^deploy\.json 顶层必须是 JSON 对象$/,
    'deploy.json root must be a JSON object',
  ],
  [
    /^fingerprint 由生成器自动生成.*$/,
    'fingerprint is managed automatically in .codd-state/ and cannot be set in deploy.json (use --new-fingerprint to regenerate)',
  ],
  [
    /^overrides 不允许在 deploy\.json 手写覆盖.*$/,
    'overrides cannot be set manually in deploy.json; resources are derived automatically from hardware sizing',
  ],
  [/^不支持的 mode:\s*(.+)$/, 'Unsupported mode: $1'],
  [/^apps 至少需要配置 1 个业务库$/, 'apps must define at least 1 database'],
  [/^apps 中存在重复数据库名:\s*(.+)$/, 'Duplicate database name in apps: $1'],
  [
    /^auth\.keyFile 须为 16-1024 位单行 base64 字符串$/,
    'auth.keyFile must be a 16-1024 char single-line base64 string',
  ],
  [
    /^replica-set 模式下三机 hostPort 必须与 port 一致$/,
    'In replica-set mode, hostPort must match port on all nodes',
  ],
  [
    /^networkMode=host 下容器直接使用宿主机网络栈.*$/,
    'With networkMode=host, hostPort must match port',
  ],
  [
    /^macOS 节点运行在 Podman 虚拟机内.*$/,
    'macOS nodes run inside a Podman VM and do not support networkMode=host; use bridge',
  ],
  [
    /^(\S+) 模式需要恰好 (\d+) 个 nodes 定义$/,
    '$1 mode requires exactly $2 nodes',
  ],
  [/^nodes 存在重复名称:\s*(.+)$/, 'Duplicate node name: $1'],
  [/^nodes 存在重复 host:\s*(.+)$/, 'Duplicate node host: $1'],
  [
    /^replica-set 模式 nodes 存在重复 bindIp:\s*(.+)$/,
    'Duplicate bindIp in replica-set nodes: $1',
  ],
  [
    /^nodes 中存在完全重复的节点定义 \(索引 (\d+) 与 (\d+)\)$/,
    'Identical duplicate node definitions found (indices $1 and $2)',
  ],
  [
    /^(\S+) 包含不支持的字段:\s*'([^']+)'$/,
    "$1 contains unsupported field '$2'",
  ],
  [
    /^(\S+) 必须为非空字母数字字符串, 且不能为 CHANGE_ME$/,
    '$1 must be a non-empty alphanumeric string and not CHANGE_ME',
  ],
  [
    /^(\S+) 必须为 (\d+)-(\d+) 之间的整数, 当前为 (.+)$/,
    '$1 must be an integer between $2 and $3 (got $4)',
  ],
  [
    /^(\S+) 必须为 ([\d.]+)-([\d.]+) 之间的有限数字, 当前为 (.+)$/,
    '$1 must be a finite number between $2 and $3 (got $4)',
  ],
  [
    /^(\S+) 须为 (\d+)-(\d+) 之间的安全整数, 当前为 (.+)$/,
    '$1 must be a safe integer between $2 and $3 (got $4)',
  ],
  [
    /^(\S+) 格式非法或含不允许字符:\s*'([^']*)'$/,
    "$1 has invalid format or disallowed characters: '$2'",
  ],
  [
    /^(\S+) 须为合规 DNS-1123 标签.*<= (\d+) 字符\), 当前为 '([^']*)'$/,
    "$1 must be a valid DNS-1123 label (lowercase alphanumeric & '-', <= $2 chars; got '$3')",
  ],
  [
    /^(\S+) 须为合规 Kubernetes 资源名.*, 当前为 '([^']*)'$/,
    "$1 must be a valid Kubernetes resource name (<= 253 chars; got '$2')",
  ],
  [/^(\S+) 只允许 (.+?), 当前为 '([^']*)'$/, "$1 only allows $2 (got '$3')"],
  [/^(\S+) 只允许 linux 或 macos$/, "$1 must be 'linux' or 'macos'"],
  [
    /^(\S+) 必须为布尔值 \(true 或 false\)$/,
    '$1 must be a boolean (true or false)',
  ],
  [/^(\S+) 必须为字符串$/, '$1 must be a string'],
  [/^(\S+) 必须是字符串$/, '$1 must be a string'],
  [/^(\S+) 必须是 JSON 对象$/, '$1 must be a JSON object'],
  [/^(\S+) 必须是 JSON 数组$/, '$1 must be a JSON array'],
  [/^(\S+) 不能为空$/, '$1 cannot be empty'],
  [
    /^(\S+) 必须为安全的命令名或绝对路径.*$/,
    '$1 must be a safe command name or absolute path (no .. or shell metacharacters)',
  ],
  [/^(\S+) 中的 SSH 端口号非法:\s*'([^']*)'$/, "$1 has invalid SSH port: '$2'"],
  [
    /^(\S+) 中的私钥路径格式非法:\s*'([^']*)'$/,
    "$1 has invalid identity file path: '$2'",
  ],
  [
    /^(\S+) 中的登录用户名非法:\s*'([^']*)'$/,
    "$1 has invalid SSH username: '$2'",
  ],
  [
    /^(\S+) 不支持直接传递 (\S+) 参数.*$/,
    '$1 does not support passing $2 directly; define a host alias in ~/.ssh/config instead',
  ],
  [
    /^(\S+) 包含不支持的参数 '([^']*)'.*$/,
    "$1 contains unsupported SSH option '$2'; provide 'user@host' or an SSH host alias",
  ],
  [
    /^(\S+) 包含非法特殊字符:\s*'([^']*)'$/,
    "$1 contains disallowed special characters: '$2'",
  ],
  [
    /^(\S+) 未识别到主机名或 IP.*$/,
    "$1 did not contain a recognizable host or IP (e.g. 'ops@10.0.0.2' or SSH alias)",
  ],
  [
    /^(\S+) 目标地址格式非法:\s*'([^']*)'$/,
    "$1 has invalid target address: '$2'",
  ],
  [
    /^业务库名 '([^']*)' 非法.*$/,
    "Invalid database name '$1' (1-63 chars: letters, digits, '_', '-')",
  ],
  [
    /^业务库名 '([^']*)' 使用了保留系统库名.*$/,
    "Database name '$1' is reserved (admin / local / config)",
  ],
  [
    /^业务库 '([^']*)' 的账号名必须为非空字母数字字符串.*$/,
    "Username for database '$1' must be a non-empty alphanumeric string and not CHANGE_ME",
  ],
  [
    /^业务库 '([^']*)' 的密码必须为非空字母数字字符串.*$/,
    "Password for database '$1' must be a non-empty alphanumeric string and not CHANGE_ME",
  ],
  [
    /^(\S+\.)?bindIp 必须是合法 IPv4 地址, 当前为 '([^']*)'$/,
    "$1bindIp must be a valid IPv4 address (got '$2')",
  ],
  [
    /^(\S+\.)?replica-set 模式 bindIp 不能是 (\S+).*$/,
    '$1replica-set bindIp cannot be $2; provide a private LAN or WireGuard IP',
  ],
  [
    /^(\S+) 必须是安全的绝对路径.*$/,
    "$1 must be a safe absolute path starting with '/' (no '..', spaces, quotes, or CHANGE_ME)",
  ],
  [
    /^(\S+) 不能使用示例占位路径 '\/path\/to'.*$/,
    "$1 cannot use placeholder path '/path/to'; provide a real absolute path",
  ],
  [
    /^(\S+) 不能使用受保护的系统核心目录 '([^']+)'.*$/,
    "$1 cannot use protected system directory '$2'; choose a data directory instead",
  ],
  [
    /^(\S+) macOS 节点路径不能位于系统核心目录 '([^']+)' 下.*$/,
    "$1 on macOS cannot be inside system directory '$2'; use /Users/..., /Volumes/..., or /opt/...",
  ],
];

export function localizeCoddError(
  message: string,
  locale: Locale = currentLocale,
): string {
  if (locale === 'zh') return message;
  for (const [pattern, replacement] of CODD_ERROR_RULES) {
    if (pattern.test(message)) {
      return message
        .replace(pattern, replacement)
        .replace(/、/g, ', ')
        .replace(/\s+或\s+/g, ' or ');
    }
  }
  return message
    .replace(/^未找到配置文件\s*/, 'Configuration file not found: ')
    .replace(/^无法读取配置文件\s*/, 'Failed to read configuration file: ')
    .replace(/^配置文件 JSON 语法错误/, 'Invalid JSON syntax in configuration')
    .replace(/请运行 codd --help 查看说明/g, "run 'codd --help' for usage")
    .replace(/请运行 codd --help 查看用法/g, "run 'codd --help' for usage");
}
