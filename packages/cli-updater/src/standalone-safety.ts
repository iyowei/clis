/**
 * 独立一键脚本安装标记与同步卸载共享路径安全原语:
 * - 拦截双/多斜杠设备前缀、UNC、NTFS 尾点/尾空格与混斜杠路径;
 * - 拦截系统保留根、8.3 首段短名与用户家目录本体作为 dataDir / binDir;
 * - 强制拓扑不变量 (`runtimeDir === <dataDir>/runtime`, `appDir === <dataDir>/apps/<tool>` 或旧平铺 `<dataDir>/<tool>`);
 * - 逐段校验祖先链无符号链接 (豁免 macOS 非叶 `/var`/`/tmp`/`/etc`)。
 */
import { lstatSync, readlinkSync, realpathSync } from 'node:fs';
import { posix, resolve, win32 } from 'node:path';

const CONTROL_CHAR_RE = /[\0\r\n]/;
const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);
const WIN32_RESERVED_DATA_ROOT_RE =
  /^[a-z]:(?:$|\/(?:windows|program files(?: \(x86\))?|programdata)(?:\/|$)|\/users(?:\/[^/]+)?$|\/[^/]*~\d+(?:\.[^/]+)?(?:\/|$))/;
const WIN32_RESERVED_BIN_DIR_RE =
  /^[a-z]:(?:$|\/(?:windows|program files(?: \(x86\))?|programdata)(?:\/|$)|\/users$|\/[^/]*~\d+(?:\.[^/]+)?(?:\/|$))/;
const POSIX_RESERVED_DATA_ROOTS = new Set([
  '/',
  '/usr',
  '/bin',
  '/sbin',
  '/etc',
  '/var',
  '/opt',
  '/tmp',
  '/private',
  '/private/etc',
  '/private/tmp',
  '/private/var',
  '/system',
  '/library',
  '/applications',
  '/users',
  '/home',
  '/root',
]);
const POSIX_RESERVED_BIN_DIRS = new Set([
  '/',
  '/bin',
  '/sbin',
  '/usr',
  '/usr/bin',
  '/usr/sbin',
  '/etc',
  '/var',
  '/private',
  '/private/etc',
  '/private/var',
  '/system',
  '/library',
  '/applications',
]);

export function isAbsoluteAnyFlavor(rawPath: string): boolean {
  if (CONTROL_CHAR_RE.test(rawPath)) return false;
  // 拒绝任意双/多斜杠设备前缀 (\\?\、//?/、/\?\、///?/) 与 UNC 路径 (\\srv\share、//srv/share)
  if (/^[\\/]{2}/.test(rawPath)) return false;
  if (rawPath.startsWith('/')) {
    if (rawPath.includes('\\') || /\/{2,}/.test(rawPath)) return false;
    const segs = rawPath.replace(/\/+$/, '').split('/');
    if (segs.includes('.') || segs.includes('..')) return false;
    return posix.isAbsolute(rawPath);
  }
  if (/^[A-Za-z]:[/\\]/.test(rawPath)) {
    const slashNorm = rawPath.replaceAll('\\', '/');
    if (/\/{2,}/.test(slashNorm)) return false;
    const segs = slashNorm.replace(/\/+$/, '').split('/');
    if (segs.includes('.') || segs.includes('..')) return false;
    if (segs.slice(1).some((seg) => /[.\s]+$/.test(seg))) return false;
    return win32.isAbsolute(rawPath);
  }
  return false;
}

export function isWinStylePath(rawPath: string): boolean {
  return /^(?:[A-Za-z]:[/\\]|\\\\)/.test(rawPath);
}

export function normalizeCanonicalPath(rawPath: string): string {
  const isWin = isWinStylePath(rawPath);
  const resolved = isWin ? win32.normalize(rawPath) : posix.normalize(rawPath);
  return (isWin ? resolved.replaceAll('\\', '/') : resolved).replace(
    /\/+$/,
    '',
  );
}

/** 按路径所属 OS 风味生成可比对形式: Windows 大小写折叠, POSIX 严格区分大小写 */
export function normalizeComparablePath(rawPath: string): string {
  const norm = normalizeCanonicalPath(rawPath);
  return isWinStylePath(rawPath) ? norm.toLowerCase() : norm;
}

export function hasTraversalSegment(rawPath: string): boolean {
  const segs = rawPath.replaceAll('\\', '/').split('/');
  return segs.includes('..');
}

export function isExpectedBinName(binPath: string, tool: string): boolean {
  const norm = normalizeCanonicalPath(binPath);
  const slash = norm.lastIndexOf('/');
  const rawBase = slash >= 0 ? norm.slice(slash + 1) : norm;
  if (isWinStylePath(binPath)) {
    const base = rawBase.toLowerCase();
    const expected = tool.toLowerCase();
    return (
      base === expected ||
      base === `${expected}.cmd` ||
      base === `${expected}.bat` ||
      base === `${expected}.exe`
    );
  }
  return rawBase === tool;
}

export function isSafeStandaloneDataDir(dataDir: string): boolean {
  const norm = normalizeCanonicalPath(dataDir).toLowerCase();
  if (norm === '') return false;
  if (/^[a-z]:/.test(norm)) {
    return !WIN32_RESERVED_DATA_ROOT_RE.test(norm);
  }
  if (
    POSIX_RESERVED_DATA_ROOTS.has(norm) ||
    norm.startsWith('/system/') ||
    /^\/(?:users|home)\/[^/]+$/.test(norm)
  ) {
    return false;
  }
  return true;
}

export function isSafeStandaloneBinDir(binPath: string): boolean {
  const normBin = normalizeCanonicalPath(binPath).toLowerCase();
  const slash = normBin.lastIndexOf('/');
  const binDir = slash <= 0 ? '/' : normBin.slice(0, slash);
  if (/^[a-z]:/.test(normBin)) {
    return !WIN32_RESERVED_BIN_DIR_RE.test(binDir);
  }
  if (POSIX_RESERVED_BIN_DIRS.has(binDir) || binDir.startsWith('/system/')) {
    return false;
  }
  return true;
}

export function isSafeStandaloneTopology(
  dataDir: string,
  appDir: string,
  runtimeDir: string,
  tool: string,
): boolean {
  const isWin = isWinStylePath(dataDir);
  if (
    isWin !== isWinStylePath(appDir) ||
    isWin !== isWinStylePath(runtimeDir)
  ) {
    return false;
  }
  const normData = normalizeComparablePath(dataDir);
  const normApp = normalizeComparablePath(appDir);
  const normRuntime = normalizeComparablePath(runtimeDir);
  const tName = isWin ? tool.toLowerCase() : tool;
  if (normRuntime !== `${normData}/runtime`) return false;
  return (
    normApp === `${normData}/apps/${tName}` ||
    normApp === `${normData}/${tName}`
  );
}

export function isValidStandalonePathLayout(input: {
  tool: string;
  dataDir: string;
  appDir: string;
  runtimeDir: string;
  binPath: string;
}): boolean {
  const paths = [input.dataDir, input.appDir, input.runtimeDir, input.binPath];
  return (
    !paths.some((p) => !isAbsoluteAnyFlavor(p) || hasTraversalSegment(p)) &&
    isSafeStandaloneDataDir(input.dataDir) &&
    isSafeStandaloneBinDir(input.binPath) &&
    isSafeStandaloneTopology(
      input.dataDir,
      input.appDir,
      input.runtimeDir,
      input.tool,
    ) &&
    isExpectedBinName(input.binPath, input.tool)
  );
}

export function isReservedSystemParentDir(dirPath: string): boolean {
  const norm = normalizeCanonicalPath(dirPath).toLowerCase();
  if (norm === '' || norm === '/') return true;
  if (/^[a-z]:/.test(norm)) {
    return WIN32_RESERVED_DATA_ROOT_RE.test(norm);
  }
  return (
    POSIX_RESERVED_DATA_ROOTS.has(norm) ||
    POSIX_RESERVED_BIN_DIRS.has(norm) ||
    /^\/(?:users|home)\/[^/]+$/.test(norm) ||
    norm.startsWith('/system/')
  );
}

/** 剥除 Windows 扩展/设备路径前缀 (`\\?\`、`\\.\`、`//?/`、`//./` 与大小写无关的 `\\?\UNC\` / `//?/UNC/`) */
export function stripWinExtendedPrefix(p: string): string {
  if (/^[\\/]{2}[?.][\\/]unc[\\/]/i.test(p)) return `\\\\${p.slice(8)}`;
  return /^[\\/]{2}[?.][\\/]/.test(p) ? p.slice(4) : p;
}

type LinkProbe =
  { kind: 'link'; target: string } | { kind: 'none' } | { kind: 'error' };

function probePathSymlink(cur: string): LinkProbe {
  try {
    return lstatSync(cur).isSymbolicLink()
      ? { kind: 'link', target: readlinkSync(cur) }
      : { kind: 'none' };
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    if (code === 'ENOENT' || code === 'ENOTDIR') return { kind: 'none' };
    return { kind: 'error' };
  }
}

function splitPathParts(tail: string, isWin: boolean): string[] {
  return tail.split(isWin ? /[\\/]+/ : /\/+/).filter((s) => s !== '');
}

function buildPathFromParts(
  root: string,
  parts: readonly string[],
  isWin: boolean,
): string {
  if (parts.length === 0) return root;
  const sep = isWin ? '\\' : '/';
  const base =
    root.endsWith('/') || root.endsWith('\\') ? root : `${root}${sep}`;
  return `${base}${parts.join(sep)}`;
}

/** 按内核从左到右逐段语义展开可能不存在或含悬空软链的物理路径 (严格绑定宿主 platform, 先展开所有前置软链再处理 `..`, 遇环或权限错 fail-closed 返 null) */
function resolveRealBestEffortPath(
  rawPath: string,
  resolveRealExact: (p: string) => string | null,
  platform: NodeJS.Platform = process.platform,
): string | null {
  const isWin = platform === 'win32';
  const ops = isWin ? win32 : posix;
  const isWinDriveRootRel = (v: string): boolean =>
    isWin && (v.startsWith('\\') || v.startsWith('/')) && !/^[\\/]{2}/.test(v);
  const isAbsForHost = (v: string): boolean =>
    isWin
      ? /^(?:[A-Za-z]:[/\\]|[\\/]{2}(?![?.][/\\])[^\\/]+[/\\][^\\/]+)/.test(v)
      : v.startsWith('/');

  const normalizedInput = isWin ? stripWinExtendedPrefix(rawPath) : rawPath;
  if (isWin && /^[A-Za-z]:(?![/\\])/.test(normalizedInput)) return null;
  let root: string;
  let queue: string[];
  if (isAbsForHost(normalizedInput)) {
    root = ops.parse(normalizedInput).root;
    queue = splitPathParts(normalizedInput.slice(root.length), isWin);
  } else if (isWinDriveRootRel(normalizedInput)) {
    const cwd = stripWinExtendedPrefix(resolve('.'));
    root = win32.parse(cwd).root;
    queue = splitPathParts(normalizedInput, true);
  } else {
    const cwd = isWin ? stripWinExtendedPrefix(resolve('.')) : resolve('.');
    root = ops.parse(cwd).root;
    queue = [
      ...splitPathParts(cwd.slice(root.length), isWin),
      ...splitPathParts(normalizedInput, isWin),
    ];
  }

  const resolvedParts: string[] = [];
  let hops = 0;
  let steps = 0;
  while (queue.length > 0) {
    steps += 1;
    if (steps > 4096) return null;
    const seg = queue.shift()!;
    if (seg === '' || seg === '.') continue;
    if (seg === '..') {
      resolvedParts.pop();
      continue;
    }
    const nextPath = buildPathFromParts(root, [...resolvedParts, seg], isWin);
    const probed = probePathSymlink(nextPath);
    if (probed.kind === 'error') return null;
    if (probed.kind === 'link') {
      hops += 1;
      if (hops > 40) return null;
      const linkTarget = isWin
        ? stripWinExtendedPrefix(probed.target)
        : probed.target;
      if (isAbsForHost(linkTarget)) {
        root = ops.parse(linkTarget).root;
        resolvedParts.length = 0;
        queue = [
          ...splitPathParts(linkTarget.slice(root.length), isWin),
          ...queue,
        ];
      } else if (isWinDriveRootRel(linkTarget)) {
        resolvedParts.length = 0;
        queue = [...splitPathParts(linkTarget, true), ...queue];
      } else {
        queue = [...splitPathParts(linkTarget, isWin), ...queue];
      }
      continue;
    }
    resolvedParts.push(seg);
  }

  for (let i = resolvedParts.length; i >= 0; i -= 1) {
    const prefixPath = buildPathFromParts(
      root,
      resolvedParts.slice(0, i),
      isWin,
    );
    const exact = resolveRealExact(prefixPath);
    if (exact !== null) {
      const rest = resolvedParts.slice(i);
      if (rest.length === 0) return exact;
      return buildPathFromParts(exact, rest, isWin);
    }
  }
  return buildPathFromParts(root, resolvedParts, isWin);
}

function resolveRealExactSafe(p: string): string | null {
  try {
    return stripWinExtendedPrefix((realpathSync.native ?? realpathSync)(p));
  } catch {
    return null;
  }
}

function normCanonical(p: string, platform: NodeJS.Platform): string {
  const norm = (platform === 'win32' ? p.replaceAll('\\', '/') : p).replace(
    /\/+$/,
    '',
  );
  return platform === 'win32' || platform === 'darwin'
    ? norm.toLowerCase()
    : norm;
}

/** 核验物理 `realpath` 是否与用户家目录重合、直属其下或为其严格祖先 (严格绑定宿主 platform, 阻断别名/悬空软链/连根删 `$HOME`) */
export function isRealPathHomeOrDirectChild(
  configDir: string,
  homeDir?: string,
  platform: NodeJS.Platform = process.platform,
): boolean {
  if (homeDir === undefined || homeDir.trim() === '') return false;
  const realCfg = resolveRealExactSafe(configDir);
  if (realCfg === null) return false;
  const realHome = resolveRealBestEffortPath(
    homeDir.trim(),
    resolveRealExactSafe,
    platform,
  );
  if (realHome === null) return true;
  const normCfg = normCanonical(realCfg, platform);
  const normHome = normCanonical(realHome, platform);
  const cfgParent = (platform === 'win32' ? win32 : posix).dirname(realCfg);
  return (
    normCfg === normHome ||
    normCanonical(cfgParent, platform) === normHome ||
    normHome.startsWith(`${normCfg}/`)
  );
}

/** 核验给定目录是否与动态 `$HOME` 重合或为其严格祖先 (防止非标准家目录或 `CLIS_INSTALL_HOME=$HOME` 下误删 `~/runtime` 等数据) */
export function isRealPathHomeOrAncestor(
  dirPath: string,
  homeDir?: string,
  platform: NodeJS.Platform = process.platform,
): boolean {
  if (homeDir === undefined || homeDir.trim() === '') return false;
  const realDir = resolveRealBestEffortPath(
    dirPath.trim(),
    resolveRealExactSafe,
    platform,
  );
  const realHome = resolveRealBestEffortPath(
    homeDir.trim(),
    resolveRealExactSafe,
    platform,
  );
  if (realDir === null || realHome === null) return true;
  const normDir = normCanonical(realDir, platform);
  const normHome = normCanonical(realHome, platform);
  return normDir === normHome || normHome.startsWith(`${normDir}/`);
}

/** 逐段校验给定路径列表及其祖先链不含符号链接 (严格绑定目标内核 platform, 绝不在 POSIX 切入 Win32 绕过 ./C: 软链) */
export function assertPathsNoSymlinkAncestors(
  targets: readonly string[],
  isSymlinkFn?: (path: string) => boolean,
  platform: NodeJS.Platform = process.platform,
): void {
  const checkSym =
    isSymlinkFn ??
    ((p: string): boolean => {
      try {
        return lstatSync(p).isSymbolicLink();
      } catch (err) {
        const code = (err as NodeJS.ErrnoException).code;
        if (code === 'ENOENT' || code === 'ENOTDIR') return false;
        throw err;
      }
    });
  const isWin = platform === 'win32';
  const pathMod = isWin ? win32 : posix;
  for (const target of targets) {
    if (isWin ? !/^[A-Za-z]:[/\\]/.test(target) : !target.startsWith('/')) {
      throw new Error(
        `Refused uninstall path mismatched with host platform (${platform}): ${target}`,
      );
    }
    const parseInput = isWin ? target.replaceAll('/', '\\') : target;
    const { root } = pathMod.parse(parseInput);
    const parts = parseInput
      .slice(root.length)
      .split(isWin ? /[\\/]+/ : /\/+/)
      .filter(Boolean);
    let cur = root;
    for (let i = 0; i < parts.length; i += 1) {
      cur = isWin ? win32.join(cur, parts[i]!) : posix.join(cur, parts[i]!);
      const isLeaf = i === parts.length - 1;
      if (!isLeaf && platform === 'darwin' && MACOS_SYS_ROOT_LINKS.has(cur)) {
        continue;
      }
      if (checkSym(cur)) {
        throw new Error(`Refused uninstall through symlink path: ${cur}`);
      }
    }
  }
}

/** 校验独立脚本安装目录拓扑、保留根、动态 `$HOME` 防护及祖先路径无符号链接 (同步卸载前置防线) */
export function assertSafeStandaloneCleanupOrigin(
  origin: {
    tool: string;
    dataDir: string;
    appDir: string;
    runtimeDir: string;
    binPath: string;
  },
  isSymlinkFn?: (path: string) => boolean,
  platform: NodeJS.Platform = process.platform,
  homeGuard?:
    string | { homeDirs: readonly string[]; invalidExplicitHome: boolean },
): void {
  if (!isValidStandalonePathLayout(origin)) {
    throw new Error(
      `Refused unsafe standalone uninstall path layout: ${origin.dataDir}`,
    );
  }
  assertPathsNoSymlinkAncestors(
    [origin.dataDir, origin.appDir, origin.runtimeDir, origin.binPath],
    isSymlinkFn,
    platform,
  );
  if (typeof homeGuard === 'object' && homeGuard.invalidExplicitHome) {
    throw new Error(
      'Refused unsafe standalone uninstall under invalid HOME/USERPROFILE environment',
    );
  }
  let homeList: readonly string[] = [];
  if (typeof homeGuard === 'string') {
    if (homeGuard.trim() !== '') homeList = [homeGuard];
  } else if (homeGuard !== undefined) {
    homeList = homeGuard.homeDirs;
  }
  for (const homeDir of homeList) {
    for (const p of [origin.dataDir, origin.appDir, origin.runtimeDir]) {
      if (isRealPathHomeOrAncestor(p, homeDir, platform)) {
        throw new Error(
          `Refused unsafe standalone uninstall overlapping home directory: ${p}`,
        );
      }
    }
  }
}
