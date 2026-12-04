/**
 * 跨主机真机 CI 预演纯逻辑底座 (参数解析、工具链核验、跨 OS 远端脚本构造)。
 * 所有函数均为无 I/O 纯函数, 便于跨平台单测完整覆盖 Windows / Linux / macOS 路径。
 */

export type RemoteOs = 'windows' | 'linux' | 'macos';

export type RemoteMode =
  | 'auto'
  | 'verify'
  | 'verify-windows'
  | 'verify-macos'
  | 'scripts'
  | `only:${string}`;

export interface RemoteCliOptions {
  hosts: string[];
  osOverride: 'auto' | RemoteOs;
  mode: RemoteMode;
  remoteDir?: string;
  clean: boolean;
  skipInstall: boolean;
  dryRun: boolean;
  connectTimeoutSec: number;
  help: boolean;
}

export interface ExpectedToolchain {
  bunVersion?: string;
  minNodeMajor?: number;
  minNodeMinor?: number;
  nvmrcMajor?: number;
}

export interface RemoteProbe {
  os: RemoteOs;
  homeDir: string;
  bunVersion: string | null;
  nodeVersion: string | null;
  gitVersion: string | null;
  hasTar: boolean;
}

export interface ToolchainCheckResult {
  ok: boolean;
  errors: string[];
  warnings: string[];
}

export const REMOTE_HELP_TEXT = [
  '跨主机真机 CI 预演 (按需经 SSH 在真实 Windows / Linux / macOS 主机运行 scripts/ci.ts)',
  '',
  '用法: bun scripts/ci-remote.ts --host <ssh-host> [--host <ssh-host> ...] [选项]',
  '  --host <alias>              目标 SSH 主机别名 (可重复或逗号分隔; 未传时读环境变量 REMOTE_CI_HOSTS)',
  '  --os <auto|windows|linux|macos>  强制指定目标 OS (默认 auto 自动探测)',
  '  --mode <mode>               CI 模式 (默认 auto: windows→verify-windows, linux→verify, macos→verify-macos)',
  '                              可选: auto / verify / verify-windows / verify-macos / scripts / only:<step>',
  '  --remote-dir <path>         远端缓存工作目录 (默认 <HOME>/.cache/remote-ci/<repoName>, 跨轮复用 node_modules)',
  '  --clean                     清空远端工作目录含 node_modules (等价冷启动)',
  '  --skip-install              跳过 bun install --frozen-lockfile (仅适合连续快速迭代)',
  '  --dry-run                   仅探测远端 OS、工具链版本与执行计划, 不传输文件也不运行 CI',
  '  --timeout <sec>             SSH 连接超时秒数 (默认 5)',
  '  --help, -h                  显示本帮助',
  '',
  '示例:',
  '  bun run ci:remote -- --host <win-host> --host <linux-host>',
  '  REMOTE_CI_HOSTS=<win-host>,<linux-host> bun run ci:remote -- --dry-run',
  '  bun run ci:remote -- --host <win-host> --mode scripts',
].join('\n');

const VALID_OS = new Set<string>(['auto', 'windows', 'linux', 'macos']);
const FIXED_MODES = new Set<string>([
  'auto',
  'verify',
  'verify-windows',
  'verify-macos',
  'scripts',
]);

const SAFE_SSH_HOST_RE = /^[A-Za-z0-9][A-Za-z0-9._@:[\]-]*$/;
const SAFE_ONLY_STEP_RE = /^[A-Za-z0-9][A-Za-z0-9:._-]*$/;
const UNSAFE_REMOTE_DIR_RE = /[\0\r\n"&|<>%^!`$';()*?[\]\u2018-\u201E]/;

function assertSafeRemoteDir(rawDir: string): string {
  const trimmed = rawDir.trim();
  if (
    trimmed === '' ||
    trimmed.startsWith('-') ||
    trimmed.endsWith('\\') ||
    UNSAFE_REMOTE_DIR_RE.test(trimmed)
  ) {
    throw new Error(`--remote-dir 含非法 Shell 元字符或控制字符: ${rawDir}`);
  }
  const norm = trimmed.replaceAll('\\', '/').replace(/\/+$/, '');
  const isAllowedAbs =
    (norm.startsWith('/') && !norm.startsWith('//') && norm !== '/') ||
    /^[A-Za-z]:\/.+/.test(norm);
  if (!isAllowedAbs || norm.split('/').some((s) => s === '.' || s === '..')) {
    throw new Error(
      `--remote-dir 必须为非根、非 UNC 绝对路径且不含 . / .. 段: ${rawDir}`,
    );
  }
  return trimmed;
}

function addHosts(target: string[], raw: string): void {
  for (const part of raw.split(',')) {
    const trimmed = part.trim();
    if (trimmed === '') continue;
    if (!SAFE_SSH_HOST_RE.test(trimmed)) {
      throw new Error(
        `非法 SSH 主机名 "${trimmed}" (禁止前导 -、空白或 Shell/SSH 选项字符)`,
      );
    }
    if (!target.includes(trimmed)) target.push(trimmed);
  }
}

function isValidMode(value: string): value is RemoteMode {
  if (FIXED_MODES.has(value)) return true;
  if (!value.startsWith('only:')) return false;
  const step = value.slice('only:'.length).trim();
  return SAFE_ONLY_STEP_RE.test(step);
}

/** 严格解析 CLI 参数 (非法旗标、缺值或缺失主机时抛 Error) */
export function parseRemoteArgs(
  argv: readonly string[],
  env: Readonly<Record<string, string | undefined>> = process.env,
): RemoteCliOptions {
  const opts: RemoteCliOptions = {
    hosts: [],
    osOverride: 'auto',
    mode: 'auto',
    clean: false,
    skipInstall: false,
    dryRun: false,
    connectTimeoutSec: 5,
    help: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i]!;
    if (arg === '--help' || arg === '-h') {
      opts.help = true;
      continue;
    }
    if (arg === '--clean') {
      opts.clean = true;
      continue;
    }
    if (arg === '--skip-install') {
      opts.skipInstall = true;
      continue;
    }
    if (arg === '--dry-run') {
      opts.dryRun = true;
      continue;
    }
    if (
      arg === '--host' ||
      arg === '--hosts' ||
      arg === '--os' ||
      arg === '--mode' ||
      arg === '--remote-dir' ||
      arg === '--timeout'
    ) {
      const val = argv[i + 1];
      if (val === undefined || val.startsWith('-')) {
        throw new Error(`旗标 ${arg} 缺少参数值`);
      }
      i += 1;
      if (arg === '--host' || arg === '--hosts') {
        addHosts(opts.hosts, val);
      } else if (arg === '--os') {
        if (!VALID_OS.has(val)) {
          throw new Error(
            `--os 仅支持 auto / windows / linux / macos, 实得 ${val}`,
          );
        }
        opts.osOverride = val as 'auto' | RemoteOs;
      } else if (arg === '--mode') {
        if (!isValidMode(val)) {
          throw new Error(`--mode 不受支持: ${val}`);
        }
        opts.mode = val;
      } else if (arg === '--remote-dir') {
        opts.remoteDir = assertSafeRemoteDir(val);
      } else if (arg === '--timeout') {
        const num = Number(val);
        if (!Number.isInteger(num) || num < 1 || num > 120) {
          throw new Error(`--timeout 须为 1~120 的整数秒, 实得 ${val}`);
        }
        opts.connectTimeoutSec = num;
      }
      continue;
    }
    throw new Error(`未知参数: ${arg}`);
  }

  if (!opts.help && opts.hosts.length === 0) {
    const fromEnv = env.REMOTE_CI_HOSTS?.trim() ?? '';
    if (fromEnv !== '') addHosts(opts.hosts, fromEnv);
  }
  if (!opts.help && opts.hosts.length === 0) {
    throw new Error(
      '未指定目标主机: 请传 --host <ssh-host> 或设置环境变量 REMOTE_CI_HOSTS',
    );
  }
  return opts;
}

/** 按目标 OS 与 --mode 解析传给 scripts/ci.ts 的参数列表 */
export function resolveCiArgsForMode(
  mode: RemoteMode,
  remoteOs: RemoteOs,
): string[] {
  if (mode === 'auto') {
    if (remoteOs === 'windows') return ['--verify-windows'];
    if (remoteOs === 'macos') return ['--verify-macos'];
    return ['--verify'];
  }
  if (mode === 'verify') return ['--verify'];
  if (mode === 'verify-windows') return ['--verify-windows'];
  if (mode === 'verify-macos') return ['--verify-macos'];
  if (mode === 'scripts') return ['--only', 'test:scripts'];
  return ['--only', mode.slice('only:'.length).trim()];
}

/** 将 PowerShell 脚本编码为 UTF-16LE Base64 (供 pwsh -EncodedCommand 使用, 免疫 cmd.exe 引号转义) */
export function encodePowerShellCommand(script: string): string {
  return Buffer.from(script, 'utf16le').toString('base64');
}

/** 安全单引号转义 POSIX shell 片段 */
export function quotePosixArg(value: string): string {
  return `'${value.replaceAll("'", "'\\''")}'`;
}

/** 安全单引号转义 PowerShell 字符串字面量 (覆盖 ASCII 与 Unicode 弯单引号 U+2018-U+201B) */
export function quotePsLiteral(value: string): string {
  return `'${value.replace(/['\u2018-\u201B]/g, '$&$&')}'`;
}

/** 从根 package.json 与 .nvmrc 解析期望工具链版本 */
export function parseExpectedToolchain(
  pkg: Readonly<Record<string, unknown>>,
  nvmrcText: string | null,
): ExpectedToolchain {
  const expected: ExpectedToolchain = {};
  if (typeof pkg.packageManager === 'string') {
    const bunMatch = pkg.packageManager.match(/^bun@(\d+\.\d+\.\d+)/);
    if (bunMatch !== null) expected.bunVersion = bunMatch[1];
  }
  if (
    pkg.engines !== null &&
    typeof pkg.engines === 'object' &&
    !Array.isArray(pkg.engines)
  ) {
    const nodeRange = (pkg.engines as Record<string, unknown>).node;
    if (typeof nodeRange === 'string') {
      const nodeMatch = nodeRange.match(/>=\s*(\d+)(?:\.(\d+))?/);
      if (nodeMatch !== null) {
        expected.minNodeMajor = Number(nodeMatch[1]);
        expected.minNodeMinor = Number(nodeMatch[2] ?? '0');
      }
    }
  }
  if (nvmrcText !== null) {
    const nvmMatch = nvmrcText.trim().match(/^v?(\d+)/);
    if (nvmMatch !== null) expected.nvmrcMajor = Number(nvmMatch[1]);
  }
  return expected;
}

function parseSemver(raw: string): { major: number; minor: number } | null {
  const m = raw.trim().match(/^v?(\d+)\.(\d+)/);
  if (m === null) return null;
  return { major: Number(m[1]), minor: Number(m[2]) };
}

/** 核验远端主机工具链是否满足仓库基线 (缺失或 Node 低于 engines.node 硬拦截) */
export function checkRemoteToolchain(
  probe: RemoteProbe,
  expected: ExpectedToolchain,
): ToolchainCheckResult {
  const errors: string[] = [];
  const warnings: string[] = [];

  if (probe.bunVersion === null) {
    errors.push('远端缺少 bun (无法安装依赖与执行 scripts/ci.ts)');
  } else if (
    expected.bunVersion !== undefined &&
    probe.bunVersion !== expected.bunVersion
  ) {
    warnings.push(
      `远端 bun ${probe.bunVersion} 与仓库声明 bun@${expected.bunVersion} 存在小版本差`,
    );
  }

  if (probe.nodeVersion === null) {
    errors.push('远端缺少 node (双运行时单测与 npm 装包冒烟需要 Node)');
  } else if (expected.minNodeMajor !== undefined) {
    const parsed = parseSemver(probe.nodeVersion);
    const minMinor = expected.minNodeMinor ?? 0;
    if (
      parsed === null ||
      parsed.major < expected.minNodeMajor ||
      (parsed.major === expected.minNodeMajor && parsed.minor < minMinor)
    ) {
      errors.push(
        `远端 node ${probe.nodeVersion} 低于仓库要求 >=${expected.minNodeMajor}.${minMinor}.0`,
      );
    } else if (
      expected.nvmrcMajor !== undefined &&
      parsed.major !== expected.nvmrcMajor
    ) {
      warnings.push(
        `远端 node ${probe.nodeVersion} 与 .nvmrc 主版本 (${expected.nvmrcMajor}) 不同`,
      );
    }
  }

  if (probe.gitVersion === null) {
    errors.push('远端缺少 git (产物清单与仓库卫生测试需要 git)');
  }
  if (!probe.hasTar) {
    errors.push('远端缺少 tar (无法解包工作区快照)');
  }

  return { ok: errors.length === 0, errors, warnings };
}

/** 解析远端探测输出 (KEY=VALUE 行) */
export function parseProbeOutput(os: RemoteOs, stdout: string): RemoteProbe {
  const map = new Map<string, string>();
  for (const rawLine of stdout.split(/\r?\n/)) {
    const eq = rawLine.indexOf('=');
    if (eq <= 0) continue;
    const key = rawLine.slice(0, eq).trim();
    const val = rawLine.slice(eq + 1).trim();
    map.set(key, val);
  }
  const nonEmpty = (key: string): string | null => {
    const v = map.get(key);
    return v === undefined || v === '' ? null : v;
  };
  return {
    os,
    homeDir: map.get('HOME_DIR') ?? '',
    bunVersion: nonEmpty('BUN_VER'),
    nodeVersion: nonEmpty('NODE_VER'),
    gitVersion: nonEmpty('GIT_VER'),
    hasTar: map.get('HAS_TAR') === '1',
  };
}

/** 计算默认远端缓存目录 (Windows 用正斜杠以兼容 bsdtar 与 pwsh) */
export function resolveDefaultRemoteDir(
  remoteOs: RemoteOs,
  homeDir: string,
  repoName: string,
): string {
  const safeRepo = repoName.replace(/[^A-Za-z0-9._-]+/g, '-');
  const trimmedHome = homeDir.replace(/[\\/]+$/, '');
  if (remoteOs === 'windows') {
    const posixHome = trimmedHome.replaceAll('\\', '/');
    return `${posixHome}/.cache/remote-ci/${safeRepo}`;
  }
  return `${trimmedHome}/.cache/remote-ci/${safeRepo}`;
}

/** 构造 Windows 远端探测 PowerShell 脚本 */
export function buildWindowsProbeScript(): string {
  return [
    '$ErrorActionPreference = "SilentlyContinue"',
    '$bun = (Get-Command bun -ErrorAction SilentlyContinue) ? (& bun --version 2>$null) : ""',
    '$node = (Get-Command node -ErrorAction SilentlyContinue) ? (& node --version 2>$null) : ""',
    '$git = (Get-Command git -ErrorAction SilentlyContinue) ? (& git --version 2>$null) : ""',
    '$tar = (Get-Command tar -ErrorAction SilentlyContinue) ? "1" : "0"',
    'Write-Output ("HOME_DIR=" + $env:USERPROFILE)',
    'Write-Output ("BUN_VER=" + ($bun | Select-Object -First 1))',
    'Write-Output ("NODE_VER=" + ($node | Select-Object -First 1))',
    'Write-Output ("GIT_VER=" + ($git | Select-Object -First 1))',
    'Write-Output ("HAS_TAR=" + $tar)',
  ].join('\n');
}

/** 构造 POSIX 远端探测 bash 脚本 */
export function buildPosixProbeScript(): string {
  return [
    'printf "HOME_DIR=%s\\n" "$HOME"',
    'printf "BUN_VER=%s\\n" "$(bun --version 2>/dev/null || true)"',
    'printf "NODE_VER=%s\\n" "$(node --version 2>/dev/null || true)"',
    'printf "GIT_VER=%s\\n" "$(git --version 2>/dev/null || true)"',
    'if command -v tar >/dev/null 2>&1; then printf "HAS_TAR=1\\n"; else printf "HAS_TAR=0\\n"; fi',
  ].join('; ');
}

/** 构造 Windows 远端目录预备脚本 (保留 node_modules 与 .turbo 缓存, 清除其余旧文件防删档残留) */
export function buildWindowsPrepScript(
  remoteDir: string,
  clean: boolean,
): string {
  const safeDir = assertSafeRemoteDir(remoteDir);
  const dirLit = quotePsLiteral(safeDir);
  if (clean) {
    return [
      '$ErrorActionPreference = "Stop"',
      `$dir = ${dirLit}`,
      'if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }',
      'New-Item -ItemType Directory -Force -Path $dir | Out-Null',
    ].join('\n');
  }
  return [
    '$ErrorActionPreference = "Stop"',
    `$dir = ${dirLit}`,
    'New-Item -ItemType Directory -Force -Path $dir | Out-Null',
    'Get-ChildItem -Force -LiteralPath $dir | Where-Object { $_.Name -notin @("node_modules", ".turbo") } | Remove-Item -Recurse -Force',
  ].join('\n');
}

/** 构造 POSIX 远端目录预备脚本 (保留 node_modules 与 .turbo 缓存, 清除其余旧文件防删档残留) */
export function buildPosixPrepScript(
  remoteDir: string,
  clean: boolean,
): string {
  const safeDir = assertSafeRemoteDir(remoteDir);
  const qDir = quotePosixArg(safeDir);
  if (clean) {
    return `set -eu; rm -rf -- ${qDir}; mkdir -p -- ${qDir}`;
  }
  return [
    'set -eu',
    `mkdir -p -- ${qDir}`,
    `find ${qDir} -mindepth 1 -maxdepth 1 ! -name node_modules ! -name .turbo -exec rm -rf -- {} +`,
  ].join('; ');
}

/** 构造 Windows 远端执行脚本 (重建单提交干净 git 视图 + frozen-lockfile 安装 + ci.ts) */
export function buildWindowsRunScript(
  remoteDir: string,
  ciArgs: readonly string[],
  skipInstall: boolean,
): string {
  const safeDir = assertSafeRemoteDir(remoteDir);
  const dirLit = quotePsLiteral(safeDir);
  const argsList = ciArgs.map(quotePsLiteral).join(' ');
  const lines = [
    '$ErrorActionPreference = "Stop"',
    '[Console]::OutputEncoding = [System.Text.Encoding]::UTF8',
    '$env:CI = "1"',
    '$env:TURBO_TELEMETRY_DISABLED = "1"',
    `Set-Location -LiteralPath ${dirLit}`,
    'if (Test-Path -LiteralPath ".git") { Remove-Item -LiteralPath ".git" -Recurse -Force }',
    '& git init -q; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }',
    '& git config core.autocrlf false; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }',
    '& git config user.name "ci-remote"; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }',
    '& git config user.email "ci-remote@local"; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }',
    '& git add -A; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }',
    '& git commit -q --no-verify -m "ci-remote snapshot"; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }',
  ];
  if (!skipInstall) {
    lines.push(
      '& bun install --frozen-lockfile; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }',
    );
  }
  lines.push(
    `& bun scripts/ci.ts ${argsList}; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`,
  );
  return lines.join('\n');
}

/** 构造 POSIX 远端执行脚本 (重建单提交干净 git 视图 + frozen-lockfile 安装 + ci.ts) */
export function buildPosixRunScript(
  remoteDir: string,
  ciArgs: readonly string[],
  skipInstall: boolean,
): string {
  const safeDir = assertSafeRemoteDir(remoteDir);
  const qDir = quotePosixArg(safeDir);
  const qCiArgs = ciArgs.map(quotePosixArg).join(' ');
  const parts = [
    'set -eu',
    'export CI=1 TURBO_TELEMETRY_DISABLED=1',
    `cd -- ${qDir}`,
    'rm -rf .git',
    'git init -q',
    'git config core.autocrlf false',
    'git config user.name "ci-remote"',
    'git config user.email "ci-remote@local"',
    'git add -A',
    'git commit -q --no-verify -m "ci-remote snapshot"',
  ];
  if (!skipInstall) {
    parts.push('bun install --frozen-lockfile');
  }
  parts.push(`bun scripts/ci.ts ${qCiArgs}`);
  return parts.join(' && ');
}
