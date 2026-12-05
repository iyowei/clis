/**
 * 独立一键脚本安装标记 (`.clis-install.json`) 解析与安全校验。
 *
 * 安全不变量:
 * 1. `tool` 严格限制为小写字母、数字与连字符 (`^[a-z0-9][a-z0-9-]{0,31}$`), 阻断 staging/backup 目录名路径穿越;
 * 2. `packageName` 须通过合法 npm 包名校验;
 * 3. `dataDir` / `appDir` / `runtimeDir` / `binPath` 必须全部为绝对路径且不含控制字符, 杜绝相对工作目录 (CWD) 二进制劫持;
 * 4. `appDir` 与 `runtimeDir` 必须位于 `dataDir` 之内, 且 `resolveStandaloneOrigin` 强制核对标记内 `appDir` 与当前包根目录一致。
 */
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { isValidPackageName } from './semver.ts';
import {
  assertSafeStandaloneCleanupOrigin,
  isValidStandalonePathLayout,
  normalizeComparablePath,
  stripWinExtendedPrefix,
} from './standalone-safety.ts';

export { assertSafeStandaloneCleanupOrigin };

/** 独立脚本安装标记文件名 */
export const STANDALONE_MARKER_FILE = '.clis-install.json';

const SAFE_TOOL_NAME_RE = /^[a-z0-9][a-z0-9-]{0,31}$/;
const CONTROL_CHAR_RE = /[\0\r\n]/;

/** 独立脚本安装标记文件内容 */
export interface StandaloneInstallMarker {
  schemaVersion: 1;
  method: 'script';
  tool: string;
  packageName: string;
  dataDir: string;
  appDir: string;
  runtimeDir: string;
  binPath: string;
  version?: string;
  updatedAt?: string;
}

/** 独立脚本安装来源结构 */
export interface StandaloneOrigin {
  kind: 'standalone';
  tool: string;
  packageName: string;
  dataDir: string;
  appDir: string;
  runtimeDir: string;
  binPath: string;
  reason: string;
  packageRoot: string;
}

/** 安全读取 UTF-8 文本文件 (不存在或不可读时返回 null) */
export function readTextOrNull(path: string): string | null {
  try {
    return readFileSync(path, 'utf8');
  } catch {
    return null;
  }
}

function asSafeString(val: unknown): string | null {
  if (typeof val !== 'string') return null;
  const trimmed = val.trim();
  if (trimmed === '' || CONTROL_CHAR_RE.test(trimmed)) return null;
  return trimmed;
}

/** 路径字段保留原始拼写 (不裁尾空格, 防 POSIX 含尾空格安装目录被截断后与 appDir 拓扑失配; Win32 尾空格仍由 isAbsoluteAnyFlavor 拦截) */
function asSafePathString(val: unknown): string | null {
  if (typeof val !== 'string') return null;
  if (val.trim() === '' || CONTROL_CHAR_RE.test(val)) return null;
  return val;
}

/** 解析并严格校验独立脚本安装标记 (`.clis-install.json`) */
export function parseStandaloneInstallMarker(
  raw: string | null | undefined,
): StandaloneInstallMarker | null {
  if (typeof raw !== 'string' || raw.trim() === '') return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return null;
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    return null;
  }
  const obj = parsed as Record<string, unknown>;
  if (obj.schemaVersion !== 1 || obj.method !== 'script') return null;

  const tool = asSafeString(obj.tool);
  const packageName = asSafeString(obj.packageName);
  const dataDir = asSafePathString(obj.dataDir);
  const appDir = asSafePathString(obj.appDir);
  const runtimeDir = asSafePathString(obj.runtimeDir);
  const binPath = asSafePathString(obj.binPath);
  if (
    tool === null ||
    !SAFE_TOOL_NAME_RE.test(tool) ||
    packageName === null ||
    !isValidPackageName(packageName) ||
    dataDir === null ||
    appDir === null ||
    runtimeDir === null ||
    binPath === null
  ) {
    return null;
  }

  if (
    !isValidStandalonePathLayout({
      tool,
      dataDir,
      appDir,
      runtimeDir,
      binPath,
    })
  ) {
    return null;
  }

  return {
    schemaVersion: 1,
    method: 'script',
    tool,
    packageName,
    dataDir,
    appDir,
    runtimeDir,
    binPath,
    version: asSafeString(obj.version) ?? undefined,
    updatedAt: asSafeString(obj.updatedAt) ?? undefined,
  };
}

/** 根据独立安装标记构建 `standalone` 来源对象 (核验 `appDir` 与实际 `packageRoot` 同源, 兼容 Windows 8.3 短路径) */
export function resolveStandaloneOrigin(
  rawPackageRoot: string,
  normalizedRoot: string,
  readText: (path: string) => string | null,
  joinPath: (base: string, ...segments: readonly string[]) => string,
  options?: {
    rawCandidates?: readonly string[];
    realpath?: (path: string) => string | null;
  },
): StandaloneOrigin | null {
  const marker = parseStandaloneInstallMarker(
    readText(joinPath(rawPackageRoot, STANDALONE_MARKER_FILE)),
  );
  if (marker === null) return null;

  const realpathFn = options?.realpath;
  const markerForms = new Set<string>([
    normalizeComparablePath(stripWinExtendedPrefix(marker.appDir)),
  ]);
  const realMarkerApp = realpathFn?.(marker.appDir) ?? null;
  if (realMarkerApp !== null && realMarkerApp !== '') {
    markerForms.add(
      normalizeComparablePath(stripWinExtendedPrefix(realMarkerApp)),
    );
  }

  // 仅依据当前运行包的真实 packageRoot / rawPackageRoot 核对 marker.appDir 同源, 不采信外部环境变量 rawCandidates
  const actualInputs = [normalizedRoot, rawPackageRoot];
  let matched = false;
  for (const cand of actualInputs) {
    const norm = normalizeComparablePath(stripWinExtendedPrefix(cand));
    if (markerForms.has(norm)) {
      matched = true;
      break;
    }
    const realCand = realpathFn?.(cand) ?? null;
    if (
      realCand !== null &&
      realCand !== '' &&
      markerForms.has(normalizeComparablePath(stripWinExtendedPrefix(realCand)))
    ) {
      matched = true;
      break;
    }
  }
  if (!matched) {
    return null;
  }

  return {
    kind: 'standalone',
    tool: marker.tool,
    packageName: marker.packageName,
    dataDir: marker.dataDir,
    appDir: marker.appDir,
    runtimeDir: marker.runtimeDir,
    binPath: marker.binPath,
    reason: '独立脚本安装 (.clis-install.json)',
    packageRoot: normalizedRoot,
  };
}

export interface ParsedExtractedPkg {
  name?: string;
  version?: string;
  bin?: unknown;
  dependencies?: Record<string, string>;
}

/** 读取解包后临时目录内的 package.json 关键字段 */
export function readExtractedPackageJson(
  stagingDir: string,
): ParsedExtractedPkg | null {
  try {
    const raw = readFileSync(join(stagingDir, 'package.json'), 'utf8');
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (typeof parsed !== 'object' || parsed === null) return null;
    const depsRaw = parsed.dependencies;
    let dependencies: Record<string, string> | undefined;
    if (
      typeof depsRaw === 'object' &&
      depsRaw !== null &&
      !Array.isArray(depsRaw)
    ) {
      const entries = Object.entries(depsRaw).filter(
        (pair): pair is [string, string] => typeof pair[1] === 'string',
      );
      if (entries.length > 0) {
        dependencies = Object.fromEntries(entries);
      }
    }
    return {
      name: typeof parsed.name === 'string' ? parsed.name : undefined,
      version: typeof parsed.version === 'string' ? parsed.version : undefined,
      bin: parsed.bin,
      dependencies,
    };
  } catch {
    return null;
  }
}

/** 尽力清理临时目录或旧备份目录 (失败不覆盖主流程结果) */
export function removeDirBestEffort(dir: string): void {
  try {
    rmSync(dir, {
      recursive: true,
      force: true,
      maxRetries: 3,
      retryDelay: 50,
    });
  } catch {
    // 忽略清理异常
  }
}

function sleepSyncMs(ms: number): void {
  const buf = new SharedArrayBuffer(4);
  Atomics.wait(new Int32Array(buf), 0, 0, ms);
}

const UNTRUSTED_STAGING_CONFIGS = [
  'bunfig.toml',
  '.bunfig.toml',
  '.npmrc',
  '.env',
  'node_modules',
  'bun.lock',
  'bun.lockb',
  'package-lock.json',
  'npm-shrinkwrap.json',
  'yarn.lock',
  'pnpm-lock.yaml',
] as const;

const STRIPPED_STAGING_PKG_FIELDS = [
  'devDependencies',
  'scripts',
  'overrides',
  'resolutions',
  'patchedDependencies',
  'workspaces',
  'optionalDependencies',
  'peerDependencies',
  'peerDependenciesMeta',
  'trustedDependencies',
  'catalog',
  'catalogs',
  'bundledDependencies',
  'bundleDependencies',
] as const;

const SAFE_DEP_NAME_RE =
  /^(?:@[a-z0-9~_][a-z0-9._~-]*\/)?[a-z0-9~_][a-z0-9._~-]*$/i;
const SAFE_DEP_VERSION_RE = /^[a-zA-Z0-9._*xX^~<>=|+\-\s]+$/;
const LOCAL_ARCHIVE_SPEC_RE = /\.(?:tgz|tar\.gz|tar)$/i;
function hasDepControlChar(s: string): boolean {
  for (let i = 0; i < s.length; i += 1) {
    const code = s.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

function isSafeDepVersionOrTag(v: string): boolean {
  if (v === '' || v.startsWith('.') || v.startsWith('-')) return false;
  if (LOCAL_ARCHIVE_SPEC_RE.test(v)) return false;
  if (v.startsWith('~') && !/^~(?:\s*[vV]?\d|=)/.test(v)) return false;
  if (/[/:\\]/.test(v)) return false;
  if (
    v
      .split(/\s+/)
      .some((tok) => tok.startsWith('.') || LOCAL_ARCHIVE_SPEC_RE.test(tok))
  ) {
    return false;
  }
  return SAFE_DEP_VERSION_RE.test(v);
}

function isSafeRegistryDepSpec(rawSpec: unknown): boolean {
  if (typeof rawSpec !== 'string') return false;
  const spec = rawSpec.trim();
  if (spec === '' || spec.length > 256 || hasDepControlChar(spec)) {
    return false;
  }
  if (spec.startsWith('npm:')) {
    const rest = spec.slice(4);
    const atIdx = rest.startsWith('@')
      ? rest.indexOf('@', 1)
      : rest.indexOf('@');
    const aliasPkg = atIdx === -1 ? rest : rest.slice(0, atIdx);
    const aliasVer = atIdx === -1 ? '' : rest.slice(atIdx + 1).trim();
    if (
      !SAFE_DEP_NAME_RE.test(aliasPkg) ||
      aliasPkg.split('/').some((seg) => seg === '.' || seg === '..')
    ) {
      return false;
    }
    return atIdx === -1 ? true : isSafeDepVersionOrTag(aliasVer);
  }
  return isSafeDepVersionOrTag(spec);
}

/** 强制校验解包 package.json 的 dependencies 仅含合法注册表版本/tag 范围, 拒收 URL / file: / git / workspace 等非注册表协议 */
export function assertSafeRegistryDependencies(deps: unknown): void {
  if (deps === undefined || deps === null) return;
  if (typeof deps !== 'object' || Array.isArray(deps)) {
    throw new Error('package.json dependencies field is invalid');
  }
  for (const [depName, depSpec] of Object.entries(
    deps as Record<string, unknown>,
  )) {
    if (
      !SAFE_DEP_NAME_RE.test(depName) ||
      depName.split('/').some((seg) => seg === '.' || seg === '..')
    ) {
      throw new Error(`Refusing invalid dependency name: ${depName}`);
    }
    if (!isSafeRegistryDepSpec(depSpec)) {
      throw new Error(
        `Refusing non-registry or unsafe dependency specifier: ${depName}@${String(depSpec)}`,
      );
    }
  }
}

/** 在暂存目录清除根级不受信任配置/预装 node_modules/锁文件, 校验 dependencies 协议白名单并剥离非生产 package.json 字段 */
export function sanitizeStagingPackageJson(stagingDir: string): void {
  for (const cfg of UNTRUSTED_STAGING_CONFIGS) {
    try {
      rmSync(join(stagingDir, cfg), { recursive: true, force: true });
    } catch {
      // 忽略单条目清理异常
    }
  }
  const pkgPath = join(stagingDir, 'package.json');
  let parsed: unknown;
  try {
    parsed = JSON.parse(readFileSync(pkgPath, 'utf8'));
  } catch {
    return;
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    return;
  }
  const obj = parsed as Record<string, unknown>;
  assertSafeRegistryDependencies(obj.dependencies);
  if (!STRIPPED_STAGING_PKG_FIELDS.some((field) => field in obj)) return;
  const prodPkg: Record<string, unknown> = { ...obj };
  for (const field of STRIPPED_STAGING_PKG_FIELDS) {
    delete prodPkg[field];
  }
  writeFileSync(pkgPath, `${JSON.stringify(prodPkg, null, 2)}\n`, 'utf8');
}

/** 创建隔离临时依赖配置文件与空家目录 (`bunfig.toml` + 双独立空 npmrc + `empty-home`), 供独立自更新补装依赖使用 */
export function createIsolatedDepConfigs(): {
  cfgDir: string;
  cleanBunfig: string;
  emptyUserNpmrc: string;
  emptyGlobalNpmrc: string;
  emptyHome: string;
} {
  const cfgDir = mkdtempSync(join(tmpdir(), 'cli-updater-depcfg-'));
  try {
    const cleanBunfig = join(cfgDir, 'bunfig.toml');
    const emptyUserNpmrc = join(cfgDir, 'empty-user.npmrc');
    const emptyGlobalNpmrc = join(cfgDir, 'empty-global.npmrc');
    const emptyHome = join(cfgDir, 'empty-home');
    mkdirSync(emptyHome, { recursive: true });
    writeFileSync(cleanBunfig, 'env = false\npreload = []\n', 'utf8');
    writeFileSync(emptyUserNpmrc, '', 'utf8');
    writeFileSync(emptyGlobalNpmrc, '', 'utf8');
    return {
      cfgDir,
      cleanBunfig,
      emptyUserNpmrc,
      emptyGlobalNpmrc,
      emptyHome,
    };
  } catch (err) {
    removeDirBestEffort(cfgDir);
    throw err;
  }
}

/** 构造独立更新补装依赖的完全隔离环境变量 (大小写无关清除宿主 npm_config_* / bun_config_* 后再注入隔离键) */
export function buildDepInstallEnv(
  baseEnv: NodeJS.ProcessEnv,
  label: 'bun' | 'npm',
  cfg: { emptyUserNpmrc: string; emptyGlobalNpmrc: string; emptyHome: string },
): NodeJS.ProcessEnv {
  const scrubbed: NodeJS.ProcessEnv = {};
  for (const [key, value] of Object.entries(baseEnv)) {
    const low = key.toLowerCase();
    if (
      low.startsWith('npm_config_') ||
      low.startsWith('bun_config_') ||
      low === 'npm_execpath' ||
      low === 'npm_lifecycle_event' ||
      low === 'npm_lifecycle_script' ||
      low === 'npm_package_json' ||
      low === 'init_cwd' ||
      low === 'bun_options' ||
      low === 'bun_inspect_preload' ||
      low === 'node_options' ||
      low === 'node_tls_reject_unauthorized'
    ) {
      continue;
    }
    scrubbed[key] = value;
  }
  const overlay: Record<string, string> =
    label === 'npm'
      ? {
          NPM_CONFIG_USERCONFIG: cfg.emptyUserNpmrc,
          NPM_CONFIG_GLOBALCONFIG: cfg.emptyGlobalNpmrc,
        }
      : {
          HOME: cfg.emptyHome,
          XDG_CONFIG_HOME: cfg.emptyHome,
          USERPROFILE: cfg.emptyHome,
        };
  const overlayLower = new Set(
    Object.keys(overlay).map((k) => k.toLowerCase()),
  );
  for (const key of Object.keys(scrubbed)) {
    if (overlayLower.has(key.toLowerCase())) delete scrubbed[key];
  }
  return { ...scrubbed, ...overlay };
}

/** 带短暂指数退避的原子目录重命名 (缓解 Windows 瞬态句柄占用) */
export function renameWithRetry(src: string, dest: string): void {
  const maxAttempts = 4;
  let lastError: unknown;
  for (let attempt = 0; attempt < maxAttempts; attempt += 1) {
    try {
      renameSync(src, dest);
      return;
    } catch (error) {
      lastError = error;
      const code =
        typeof error === 'object' && error !== null && 'code' in error
          ? String((error as { code?: unknown }).code)
          : '';
      if (
        (code === 'EBUSY' || code === 'EPERM' || code === 'EACCES') &&
        attempt + 1 < maxAttempts
      ) {
        sleepSyncMs(60 * (attempt + 1));
        continue;
      }
      throw error;
    }
  }
  throw lastError;
}
