/**
 * 跨包管理器安装来源探测器: 仅依据包真实磁盘路径、启动入口路径、包管理器环境根与
 * 可选动态全局根目录探针来判定「本 CLI 是被谁装进来的」。
 *
 * 关键不变量: 绝不依据当前进程运行时 (`process.versions.bun` / `node`) 猜测安装器!
 * clis 启动器均为 Bun 优先, 即使用户经 npm / pnpm / yarn / volta 安装, 运行时仍可能是 Bun;
 * 唯一真相来源是包本体在磁盘上的真实落位路径。
 */
import { existsSync, realpathSync } from 'node:fs';
import { posix, win32 } from 'node:path';

import {
  type HomebrewOrigin,
  resolveHomebrewOrigin,
} from './homebrew-origin.ts';
import {
  EPHEMERAL_PATH_RULES,
  GLOBAL_PATH_SIGNATURES,
} from './origin-signatures.ts';
import {
  type StandaloneOrigin,
  readTextOrNull,
  resolveStandaloneOrigin,
} from './standalone-marker.ts';
import { stripWinExtendedPrefix } from './standalone-safety.ts';

export {
  HOMEBREW_RECEIPT_FILE,
  type HomebrewOrigin,
  parseHomebrewReceiptTap,
} from './homebrew-origin.ts';
export {
  STANDALONE_MARKER_FILE,
  type StandaloneInstallMarker,
  type StandaloneOrigin,
  parseStandaloneInstallMarker,
} from './standalone-marker.ts';

/** 支持自更新执行的包管理器 / 工具管理器 */
export type PackageManager = 'bun' | 'npm' | 'pnpm' | 'yarn' | 'volta';

/** 支持手动指定的所有包管理器集合 (供参数校验与帮助复用) */
export const SUPPORTED_PACKAGE_MANAGERS: readonly PackageManager[] = [
  'bun',
  'npm',
  'pnpm',
  'yarn',
  'volta',
];

/** 临时一次性执行器类型 */
export type EphemeralRunner = 'npx' | 'bunx' | 'pnpm-dlx' | 'yarn-dlx' | 'deno';

/** 项目本地依赖建议的包管理器 */
export type ProjectPackageManager = 'bun' | 'pnpm' | 'yarn' | 'npm';

/** 安装来源判定结果 */
export type InstallOrigin =
  | {
      kind: 'global';
      pm: PackageManager;
      reason: string;
      packageRoot: string;
    }
  | StandaloneOrigin
  | HomebrewOrigin
  | {
      kind: 'ephemeral';
      runner: EphemeralRunner;
      reason: string;
      packageRoot: string;
    }
  | {
      kind: 'source';
      reason: string;
      packageRoot: string;
    }
  | {
      kind: 'local-project';
      projectDir: string;
      suggestedPm: ProjectPackageManager;
      reason: string;
      packageRoot: string;
    }
  | {
      kind: 'unknown';
      reason: string;
      packageRoot: string;
    };

/** 动态探测出的包管理器全局根目录映射 (用于自定义 prefix 兜底) */
export type GlobalRootMap = Partial<Record<PackageManager, string>>;

/** 路径探测输入 (全部可注入, 便于无副作用跨平台单元测试) */
export interface DetectOriginInput {
  /** 解析软链后的真实包根目录 */
  packageRoot: string;
  /** 可选: 未解软链的原始包目录或入口脚本路径 (保留 shim / 软链目录线索) */
  rawPaths?: readonly string[];
  /** 环境变量 (默认 process.env) */
  env?: NodeJS.ProcessEnv;
  /** 文件存在探针 (默认 existsSync) */
  pathExists?: (path: string) => boolean;
  /** 文本读取探针 (默认 readFileSync, 供独立脚本安装标记解析) */
  readText?: (path: string) => string | null;
  /** 可选: 已实查到的自定义全局根目录映射 */
  globalRoots?: GlobalRootMap;
  /** 可选: realpath 解析器 (默认 safeRealpath, 便于跨平台单测覆盖 8.3 短路径展开) */
  realpath?: (path: string) => string;
}

/** `<prefix>/lib/node_modules` 启发式兜底原因常量 (供 resolveOrigin 识别是否需要动态复核) */
export const LIB_NODE_MODULES_HEURISTIC_REASON =
  '命中标准 <prefix>/lib/node_modules 全局目录';

function isWinFlavorPath(path: string): boolean {
  return /^(?:[A-Za-z]:[/\\]|[\\/]{2}[?.][\\/]|\\\\)/.test(path);
}

/** 路径归一分隔符并剥离尾部斜杠 (仅对 Win32 盘符/UNC 路径转换反斜杠, 保留 POSIX 字面反斜杠) */
export function normalizeSlashes(path: string): string {
  return isWinFlavorPath(path)
    ? path.replaceAll('\\', '/').replace(/\/+$/, '')
    : path.replace(/\/+$/, '');
}

/** 按基础路径自身风味拼接子路径 (避免跨平台注入路径被宿主 OS 分隔符污染, 保留 POSIX 字面反斜杠) */
export function joinForPath(base: string, ...parts: string[]): string {
  return isWinFlavorPath(base)
    ? win32.join(base, ...parts)
    : posix.join(base, ...parts);
}

/** 跨平台大小写折叠路径 (仅用于目录特征与候选根去重比较) */
function foldPath(path: string): string {
  return normalizeSlashes(path).toLowerCase();
}

/** 判定 child 是否位于 parent 目录之下 (规范化 ./../冗余斜杠; Win32 剥离扩展前缀并折叠大小写, 拒绝裸盘符与盘根相对路径; POSIX 保留字面反斜杠并严格区分大小写) */
export function isWithinDir(child: string, parent: string): boolean {
  const bareDrive = /^[A-Za-z]:(?![/\\])/;
  if (bareDrive.test(parent) || bareDrive.test(child)) return false;
  const isWin = isWinFlavorPath(child) || isWinFlavorPath(parent);
  const ops = isWin ? win32 : posix;
  const rawP = isWin ? stripWinExtendedPrefix(parent) : parent;
  const rawC = isWin ? stripWinExtendedPrefix(child) : child;
  const badWin = (s: string): boolean =>
    s === '' || bareDrive.test(s) || /^[/\\](?![/\\])/.test(s);
  if (isWin ? badWin(rawP) || badWin(rawC) : rawP === '' || rawC === '') {
    return false;
  }
  const np = isWin ? ops.normalize(rawP).toLowerCase() : ops.normalize(rawP);
  const nc = isWin ? ops.normalize(rawC).toLowerCase() : ops.normalize(rawC);
  if (ops.isAbsolute(np) !== ops.isAbsolute(nc)) return false;
  const rel = ops.relative(np, nc);
  return (
    rel === '' ||
    (rel !== '..' && !rel.startsWith(`..${ops.sep}`) && !ops.isAbsolute(rel))
  );
}

/** 提取去重后的低可信辅助路径候选 (保留原始大小写以兼容区分大小写 POSIX 文件系统, 剔除已包含的真实包根) */
function collectRawCandidates(
  rawPackageRoot: string,
  packageRoot: string,
  rawPaths: readonly string[] | undefined,
): string[] {
  const seen = new Set<string>([
    isWinFlavorPath(rawPackageRoot) ? packageRoot.toLowerCase() : packageRoot,
  ]);
  const out: string[] = [];
  for (const raw of rawPaths ?? []) {
    if (typeof raw !== 'string' || raw.trim() === '') continue;
    const norm = normalizeSlashes(raw);
    const key = isWinFlavorPath(raw) ? norm.toLowerCase() : norm;
    if (!seen.has(key)) {
      seen.add(key);
      out.push(norm);
    }
  }
  return out;
}

/** 展开目录原值及其 realpath 变体 (兼容软链及 Windows 8.3 短路径 RUNNER~1) */
function expandRootVariants(
  root: string,
  realpath: (path: string) => string,
): string[] {
  const trimmed = root.trim();
  if (trimmed === '') return [];
  const out = [trimmed];
  const resolved = realpath(trimmed);
  if (foldPath(resolved) !== foldPath(trimmed)) {
    out.push(resolved);
  }
  return out;
}

/** 检查是否命中临时一次性运行目录 (npx / bunx / pnpm dlx / yarn dlx / deno) */
function detectEphemeral(
  candidates: readonly string[],
  packageRoot: string,
): InstallOrigin | null {
  for (const p of candidates) {
    for (const [runner, markers, reason] of EPHEMERAL_PATH_RULES) {
      if (markers.some((m) => p.includes(m))) {
        return { kind: 'ephemeral', runner, reason, packageRoot };
      }
    }
    if (
      (p.includes('/xfs-') && p.includes('/dlx-')) ||
      (p.includes('/berry/cache/') && p.includes('/dlx'))
    ) {
      return {
        kind: 'ephemeral',
        runner: 'yarn-dlx',
        reason: '位于 yarn dlx 临时执行目录',
        packageRoot,
      };
    }
  }
  return null;
}

interface EnvRootRule {
  pm: PackageManager;
  roots: string[];
  reason: string;
}

/** 构造已展开 realpath 的包管理器环境根规则 (NPM_CONFIG_PREFIX 收紧至 (lib/)?node_modules) */
function buildEnvRootRules(
  env: NodeJS.ProcessEnv,
  realpath: (path: string) => string,
): EnvRootRule[] {
  const rules: EnvRootRule[] = [];
  const directSpecs: readonly (readonly [
    PackageManager,
    string | undefined,
    string,
  ])[] = [
    ['volta', env.VOLTA_HOME, '位于环境变量 VOLTA_HOME 目录内'],
    ['bun', env.BUN_INSTALL, '位于环境变量 BUN_INSTALL 目录内'],
    [
      'bun',
      env.BUN_INSTALL_GLOBAL_DIR,
      '位于环境变量 BUN_INSTALL_GLOBAL_DIR 目录内',
    ],
    ['pnpm', env.PNPM_HOME, '位于环境变量 PNPM_HOME 目录内'],
  ];
  for (const [pm, rawRoot, reason] of directSpecs) {
    if (rawRoot === undefined || rawRoot.trim() === '') continue;
    const roots = expandRootVariants(rawRoot, realpath);
    if (roots.length > 0) rules.push({ pm, roots, reason });
  }
  const npmPrefix =
    env.NPM_CONFIG_PREFIX?.trim() || env.npm_config_prefix?.trim();
  if (npmPrefix !== undefined && npmPrefix !== '') {
    const npmRoots = expandRootVariants(npmPrefix, realpath).flatMap((base) => {
      const trimmed = base.trim();
      return trimmed === ''
        ? []
        : [
            joinForPath(trimmed, 'lib', 'node_modules'),
            joinForPath(trimmed, 'node_modules'),
          ];
    });
    if (npmRoots.length > 0) {
      rules.push({
        pm: 'npm',
        roots: npmRoots,
        reason: '位于环境变量 NPM_CONFIG_PREFIX 目录内',
      });
    }
  }
  return rules;
}

/** 依据包管理器显式环境变量根匹配全局安装来源 (外层按候选优先级, 内层遍历各 PM) */
function detectFromEnvRoots(
  candidates: readonly string[],
  env: NodeJS.ProcessEnv,
  packageRoot: string,
  realpath: (path: string) => string,
): InstallOrigin | null {
  if (candidates.length === 0) return null;
  const rules = buildEnvRootRules(env, realpath);
  for (const candidate of candidates) {
    for (const rule of rules) {
      if (rule.roots.some((root) => isWithinDir(candidate, root))) {
        return {
          kind: 'global',
          pm: rule.pm,
          reason: rule.reason,
          packageRoot,
        };
      }
    }
  }
  return null;
}

/** 依据各 OS 标准全局路径特征匹配 (外层按候选优先级, 内层遍历各 PM) */
function detectFromStandardPaths(
  candidates: readonly string[],
  packageRoot: string,
): InstallOrigin | null {
  for (const rawCandidate of candidates) {
    const candidate = rawCandidate.toLowerCase();
    for (const [pm, markers, reason] of GLOBAL_PATH_SIGNATURES) {
      if (markers.some((marker) => candidate.includes(marker))) {
        return { kind: 'global', pm, reason, packageRoot };
      }
    }
  }
  return null;
}

/** 依据动态实查到的包管理器全局目录映射做前缀比对 (外层按候选优先级, 内层遍历各 PM) */
function detectFromGlobalRoots(
  candidates: readonly string[],
  globalRoots: GlobalRootMap | undefined,
  packageRoot: string,
  realpath: (path: string) => string,
): InstallOrigin | null {
  if (globalRoots === undefined || candidates.length === 0) return null;
  for (const candidate of candidates) {
    for (const pm of SUPPORTED_PACKAGE_MANAGERS) {
      const root = globalRoots[pm];
      if (root === undefined || root.trim() === '') continue;
      const variants = expandRootVariants(root, realpath);
      if (variants.some((v) => isWithinDir(candidate, v))) {
        return {
          kind: 'global',
          pm,
          reason: `匹配 ${pm} 实查全局目录 (${root})`,
          packageRoot,
        };
      }
    }
  }
  return null;
}

/** 兜底识别自定义 prefix 的 POSIX npm 树: <prefix>/lib/node_modules/<pkg>, 且 <prefix> 非项目根 */
function detectFromLibNodeModulesHeuristic(
  rawPackageRoot: string,
  packageRoot: string,
  pathExists: (path: string) => boolean,
): InstallOrigin | null {
  const libIdx = packageRoot.toLowerCase().lastIndexOf('/lib/node_modules/');
  if (libIdx <= 0) return null;
  const prefixDir = packageRoot.slice(0, libIdx);
  const probeDir =
    rawPackageRoot.startsWith('\\\\') && prefixDir.startsWith('//')
      ? `\\\\${prefixDir.slice(2)}`
      : prefixDir;
  if (pathExists(joinForPath(probeDir, 'package.json'))) return null;
  return {
    kind: 'global',
    pm: 'npm',
    reason: LIB_NODE_MODULES_HEURISTIC_REASON,
    packageRoot,
  };
}

/** 按项目根目录锁文件推导推荐包管理器 */
function detectProjectPm(
  projectDir: string,
  pathExists: (path: string) => boolean,
): ProjectPackageManager {
  if (
    pathExists(joinForPath(projectDir, 'bun.lock')) ||
    pathExists(joinForPath(projectDir, 'bun.lockb'))
  ) {
    return 'bun';
  }
  if (pathExists(joinForPath(projectDir, 'pnpm-lock.yaml'))) return 'pnpm';
  if (pathExists(joinForPath(projectDir, 'yarn.lock'))) return 'yarn';
  return 'npm';
}

/** 对单组路径候选依次尝试: 显式环境变量根 → 标准全局路径 → 动态实查全局根 */
function detectGlobalForCandidates(
  candidates: readonly string[],
  input: {
    env: NodeJS.ProcessEnv;
    globalRoots?: GlobalRootMap;
    packageRoot: string;
    realpath: (path: string) => string;
  },
): InstallOrigin | null {
  if (candidates.length === 0) return null;
  return (
    detectFromEnvRoots(
      candidates,
      input.env,
      input.packageRoot,
      input.realpath,
    ) ??
    detectFromStandardPaths(candidates, input.packageRoot) ??
    detectFromGlobalRoots(
      candidates,
      input.globalRoots,
      input.packageRoot,
      input.realpath,
    )
  );
}

/**
 * 纯判定函数: 依据包路径、原始软链/入口路径、环境变量与可选实查全局目录,
 * 确定本 CLI 的安装来源。
 *
 * 判定优先级 (由确定性最高到最低):
 * 1. 本地源码开发态 (真实包根不在 node_modules 且含 src/cli.ts, 含 npm/bun link 软链开发态);
 * 2. 临时一次性运行目录 (npx / bunx / pnpm dlx / yarn dlx / deno);
 * 3. 高可信真实 packageRoot 完整匹配 (环境变量全局根 -> 标准全局路径特征 -> 动态实查全局目录);
 * 4. 低可信 rawPaths / argv[1] 完整匹配 (仅高可信均未命中时回退);
 * 5. 标准 `<prefix>/lib/node_modules/` 启发式兜底 (置于动态实查之后, 避免抢跑自定义非 npm 目录);
 * 6. 业务项目本地 node_modules 依赖 (宿主持有 package.json);
 * 7. 无法唯一定位 (unknown, 安全拒绝盲装, 引导用 --pm 显式指定)。
 *
 * ### 数据流转示例
 * ```text
 * Input:  { packageRoot: "/Users/me/.bun/install/global/node_modules/@iyowei/codd-cli", rawPaths: ["/Users/me/.bun/bin/codd"] }
 * 步骤 1: 路径归一为 POSIX + 小写折叠; 跳过源码态 (含 /node_modules/) 与临时运行器
 * 步骤 2: 高可信 packageRoot 依次匹配 env 根 (BUN_INSTALL 等) -> GLOBAL_PATH_SIGNATURES -> globalRoots
 *         命中 "/.bun/install/global/" -> 立即返回, 不降级到 rawPaths / 启发式
 * Output: { kind: 'global', pm: 'bun', reason: '命中 Bun 全局安装目录 (~/.bun)', packageRoot }
 * ```
 */
export function detectInstallOriginFromPath(
  input: DetectOriginInput,
): InstallOrigin {
  const env = input.env ?? process.env;
  const pathExists = input.pathExists ?? existsSync;
  const readText = input.readText ?? readTextOrNull;
  const realpath = input.realpath ?? safeRealpath;
  const packageRoot = normalizeSlashes(input.packageRoot);
  const foldedRoot = packageRoot.toLowerCase();
  const rawCandidates = collectRawCandidates(
    input.packageRoot,
    packageRoot,
    input.rawPaths,
  );
  const foldedRawCandidates = rawCandidates.map((c) => c.toLowerCase());

  // 1. 源码开发态 (覆盖直接跑 src/cli.ts、~/.local/bin 软链及 npm/bun link 软链进全局)
  if (
    !foldedRoot.includes('/node_modules/') &&
    pathExists(joinForPath(input.packageRoot, 'src', 'cli.ts'))
  ) {
    return {
      kind: 'source',
      reason: '包根目录位于本地源码工作树 (存在 src/cli.ts)',
      packageRoot,
    };
  }

  // 1b. 独立一键脚本安装态 (位于隔离 appDir 且存在合法 .clis-install.json, 兼容 Windows 8.3 短路径)
  if (!foldedRoot.includes('/node_modules/')) {
    const standalone = resolveStandaloneOrigin(
      input.packageRoot,
      packageRoot,
      readText,
      joinForPath,
      { rawCandidates: input.rawPaths, realpath },
    );
    if (standalone !== null) return standalone;
  }

  // 1c. Homebrew Formula 安装态 (<cellar>/<formula>/<version>/..., 含 INSTALL_RECEIPT.json 识别 tap)
  const homebrew = resolveHomebrewOrigin({
    rawPackageRoot: input.packageRoot,
    normalizedRoot: packageRoot,
    rawCandidates: input.rawPaths,
    env,
    readText,
    realpath,
    joinPath: joinForPath,
  });
  if (homebrew !== null) return homebrew;

  // 2. 临时一次性运行器 (npx / bunx / pnpm dlx / yarn dlx / deno)
  const ephemeral = detectEphemeral(
    [foldedRoot, ...foldedRawCandidates],
    packageRoot,
  );
  if (ephemeral !== null) return ephemeral;

  // 3-4. 先高可信包根, 未命中再回退低可信 rawPaths / argv[1]
  const globalCtx = {
    env,
    globalRoots: input.globalRoots,
    packageRoot,
    realpath,
  };
  const fromGlobal =
    detectGlobalForCandidates([packageRoot], globalCtx) ??
    detectGlobalForCandidates(rawCandidates, globalCtx);
  if (fromGlobal !== null) return fromGlobal;

  // 5. `<prefix>/lib/node_modules/` 启发式兜底 (位于动态实查之后)
  const fromHeuristic = detectFromLibNodeModulesHeuristic(
    input.packageRoot,
    packageRoot,
    pathExists,
  );
  if (fromHeuristic !== null) return fromHeuristic;

  // 6. 业务项目本地依赖 (<project>/node_modules/<pkg>, 取首个 /node_modules/ 防 .pnpm 嵌套)
  const nmIdx = foldedRoot.indexOf('/node_modules/');
  if (nmIdx > 0) {
    const projectDir = packageRoot.slice(0, nmIdx);
    const probeDir = input.packageRoot.startsWith('\\\\')
      ? `\\\\${projectDir.slice(2)}`
      : projectDir;
    if (pathExists(joinForPath(probeDir, 'package.json'))) {
      return {
        kind: 'local-project',
        projectDir,
        suggestedPm: detectProjectPm(probeDir, pathExists),
        reason: `位于项目本地 node_modules (${projectDir})`,
        packageRoot,
      };
    }
  }

  return {
    kind: 'unknown',
    reason: '未匹配已知全局包管理器路径或本地源码工作树',
    packageRoot,
  };
}

/** 解析真实路径 (优先 realpathSync.native 展开 Windows 8.3 短路径并剥除 `\\?\` / `\\.\` 前缀; 不可解析时回退原值) */
export function safeRealpath(path: string): string {
  try {
    const fn = realpathSync.native ?? realpathSync;
    return stripWinExtendedPrefix(fn(path));
  } catch {
    return path;
  }
}
