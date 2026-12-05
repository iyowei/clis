/**
 * Homebrew Cellar 安装来源探测与 `INSTALL_RECEIPT.json` 解析 (纯函数, 零网络)。
 *
 * 安全不变量:
 * 1. 严格区分「Homebrew Formula 安装」(位于 `<cellar>/<formula>/<version>/...`) 与
 *    「借助 Homebrew Node 执行 `npm install -g`」(位于 `/opt/homebrew/lib/node_modules/...`),
 *    并对 `node` / `bun` 等运行时 keg 内的 `/node_modules/` 路径做显式放行守卫, 避免误判;
 * 2. `formula` 与 `tap` 均须通过严格白名单正则校验 (禁止 `..`、前导 `-`、空白与控制字符),
 *    彻底阻断传给 `brew upgrade` / `brew reinstall` 时的旗标注入与路径穿越。
 */
import { posix } from 'node:path';

/** Homebrew keg 根目录下的官方安装回执文件名 */
export const HOMEBREW_RECEIPT_FILE = 'INSTALL_RECEIPT.json';

/** 标准 Homebrew Cellar 路径识别原因常量 */
export const HOMEBREW_CELLAR_REASON = '命中 Homebrew Cellar 安装目录';

const SAFE_FORMULA_RE = /^[a-z0-9][a-z0-9@._+-]{0,127}$/i;
const SAFE_TAP_RE = /^[a-z0-9][a-z0-9._-]{0,63}\/[a-z0-9][a-z0-9._-]{0,63}$/i;
const RUNTIME_KEG_RE = /^(?:node|bun|nvm|fnm|volta|pnpm|yarn)(?:@[\d.]+)?$/i;
const CONTROL_CHAR_RE = /[\0\r\n]/;

/** Homebrew 安装来源结构 */
export interface HomebrewOrigin {
  kind: 'homebrew';
  /** Formula 短名 (取自 Cellar/<formula>/<version>, 如 fan / sweep) */
  formula: string;
  /** 来源 Tap (从 INSTALL_RECEIPT.json 的 source.tap 解析, 如 iyowei/tap 或 homebrew/core) */
  tap?: string;
  /** 传给 brew upgrade / reinstall 的规范公式引用 (非 core tap 为 <tap>/<formula>, 否则 <formula>) */
  formulaRef: string;
  /** 当前版本 Cellar keg 根目录 (如 /opt/homebrew/Cellar/fan/1.9.0) */
  kegDir: string;
  /** Homebrew 安装前缀目录 (如 /opt/homebrew / /usr/local / /home/linuxbrew/.linuxbrew) */
  prefix: string;
  reason: string;
  packageRoot: string;
}

function normalizePosix(raw: string): string {
  return raw.replaceAll('\\', '/').replace(/\/+$/, '');
}

/** 校验 Homebrew 前缀/Cellar 路径为不含控制字符、点段与 node_modules 的规范 POSIX 绝对路径 */
export function isSafeHomebrewPrefix(raw: string): boolean {
  const norm = normalizePosix(raw.trim());
  if (norm === '' || !norm.startsWith('/') || CONTROL_CHAR_RE.test(norm)) {
    return false;
  }
  const segs = norm.split('/');
  if (segs.includes('.') || segs.includes('..')) return false;
  if (/(?:^|\/)node_modules(?:\/|$)/i.test(norm)) return false;
  return true;
}

function isSafeFormulaName(name: string): boolean {
  return (
    name !== '' &&
    name !== '.' &&
    name !== '..' &&
    !name.includes('..') &&
    !CONTROL_CHAR_RE.test(name) &&
    SAFE_FORMULA_RE.test(name)
  );
}

function isSafeVersionSegment(version: string): boolean {
  return (
    version !== '' &&
    version !== '.' &&
    version !== '..' &&
    !version.includes('/') &&
    !CONTROL_CHAR_RE.test(version)
  );
}

/** 从 Homebrew `INSTALL_RECEIPT.json` 安全解析 `source.tap` (非法或缺失返回 undefined) */
export function parseHomebrewReceiptTap(
  raw: string | null | undefined,
): string | undefined {
  if (typeof raw !== 'string' || raw.trim() === '') return undefined;
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return undefined;
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    return undefined;
  }
  const source = (parsed as { source?: unknown }).source;
  if (typeof source !== 'object' || source === null || Array.isArray(source)) {
    return undefined;
  }
  const tapRaw = (source as { tap?: unknown }).tap;
  if (typeof tapRaw !== 'string') return undefined;
  const tap = tapRaw.trim();
  if (
    tap === '' ||
    tap.includes('..') ||
    CONTROL_CHAR_RE.test(tap) ||
    !SAFE_TAP_RE.test(tap)
  ) {
    return undefined;
  }
  return tap;
}

interface CellarMatch {
  prefix: string;
  cellarDir: string;
  formula: string;
  kegDir: string;
}

function matchUnderCellar(
  normalizedPath: string,
  cellarDir: string,
  requireLibexecForNodeModules = false,
): CellarMatch | null {
  if (
    CONTROL_CHAR_RE.test(normalizedPath) ||
    normalizedPath.split('/').includes('..')
  ) {
    return null;
  }
  const normCellar = normalizePosix(cellarDir);
  if (normCellar === '' || !normCellar.startsWith('/')) return null;
  const lowerPath = normalizedPath.toLowerCase();
  const lowerCellar = normCellar.toLowerCase();
  if (!lowerPath.startsWith(`${lowerCellar}/`)) return null;

  const rest = normalizedPath.slice(normCellar.length + 1);
  const segments = rest.split('/');
  const formula = segments[0] ?? '';
  const version = segments[1] ?? '';
  if (!isSafeFormulaName(formula) || !isSafeVersionSegment(version)) {
    return null;
  }
  // 防止把经 Homebrew Node/Bun 等运行时 keg 安装的全局包 (无论来自 packageRoot 还是 bin 入口) 误判为 Homebrew Formula
  if (RUNTIME_KEG_RE.test(formula)) {
    return null;
  }

  const actualCellar = normalizedPath.slice(0, normCellar.length);
  const kegDir = `${actualCellar}/${formula}/${version}`;
  if (requireLibexecForNodeModules && lowerPath.includes('/node_modules/')) {
    const lowerKeg = kegDir.toLowerCase();
    if (!lowerPath.startsWith(`${lowerKeg}/libexec/lib/node_modules/`)) {
      return null;
    }
  }
  // prefix 严格由实际命中的磁盘 Cellar 派生, 绝不采信与 Cellar 解耦的外部 HOMEBREW_PREFIX
  const derivedPrefix = posix.dirname(actualCellar);
  if (!isSafeHomebrewPrefix(derivedPrefix)) return null;
  return {
    prefix: derivedPrefix,
    cellarDir: actualCellar,
    formula,
    kegDir,
  };
}

function collectConfiguredCellars(
  env: NodeJS.ProcessEnv,
  realpath: (path: string) => string,
): string[] {
  const out: string[] = [];
  const seen = new Set<string>();
  const add = (cellarDir: string): void => {
    const normCellar = normalizePosix(cellarDir);
    if (!isSafeHomebrewPrefix(normCellar) || !normCellar.endsWith('/Cellar')) {
      return;
    }
    const key = normCellar.toLowerCase();
    if (seen.has(key)) return;
    seen.add(key);
    out.push(normCellar);
  };

  const envCellar = env.HOMEBREW_CELLAR?.trim();
  if (envCellar !== undefined && envCellar !== '') {
    add(envCellar);
    const resolved = normalizePosix(realpath(envCellar));
    if (resolved !== normalizePosix(envCellar)) {
      add(resolved);
    }
  }
  const envPrefix = env.HOMEBREW_PREFIX?.trim();
  if (envPrefix !== undefined && envPrefix !== '') {
    const normPref = normalizePosix(envPrefix);
    if (isSafeHomebrewPrefix(normPref)) {
      add(`${normPref}/Cellar`);
      const resolvedPref = normalizePosix(realpath(envPrefix));
      if (resolvedPref !== normPref && isSafeHomebrewPrefix(resolvedPref)) {
        add(`${resolvedPref}/Cellar`);
      }
    }
  }
  return out;
}

const STANDARD_HOMEBREW_CELLARS: readonly string[] = [
  '/opt/homebrew/Cellar',
  '/usr/local/Cellar',
  '/home/linuxbrew/.linuxbrew/Cellar',
];

function extractHomebrewCellarLocation(
  candidate: string,
  env: NodeJS.ProcessEnv,
  realpath: (path: string) => string,
): CellarMatch | null {
  const normalized = normalizePosix(candidate);
  if (!normalized.startsWith('/')) return null;

  // 标准系统 Cellar 与 ~/.linuxbrew/Cellar 恒优先于环境变量, 防止 HOMEBREW_PREFIX 投毒劫持标准 Homebrew 安装
  for (const cellarDir of STANDARD_HOMEBREW_CELLARS) {
    const hit = matchUnderCellar(normalized, cellarDir, true);
    if (hit !== null) return hit;
  }

  // 用户自装 Linuxbrew (~/.linuxbrew/Cellar/<formula>/<version>/...)
  const lower = normalized.toLowerCase();
  const linuxbrewMarker = '/.linuxbrew/cellar/';
  const lbIdx = lower.indexOf(linuxbrewMarker);
  if (lbIdx > 0) {
    const prefix = normalized.slice(0, lbIdx + '/.linuxbrew'.length);
    const hit = matchUnderCellar(normalized, `${prefix}/Cellar`, true);
    if (hit !== null) return hit;
  }

  for (const cellarDir of collectConfiguredCellars(env, realpath)) {
    const hit = matchUnderCellar(normalized, cellarDir, true);
    if (hit !== null) return hit;
  }

  return null;
}

/** 根据包路径与可选原始路径解析 Homebrew 安装来源 */
export function resolveHomebrewOrigin(input: {
  rawPackageRoot: string;
  normalizedRoot: string;
  rawCandidates?: readonly string[];
  env: NodeJS.ProcessEnv;
  readText: (path: string) => string | null;
  realpath: (path: string) => string;
  joinPath: (base: string, ...segments: readonly string[]) => string;
}): HomebrewOrigin | null {
  const candidates: Array<{ path: string; fromRoot: boolean }> = [];
  const seen = new Set<string>();
  const push = (p: string | undefined, fromRoot: boolean): void => {
    if (typeof p !== 'string' || p.trim() === '') return;
    const norm = normalizePosix(p);
    if (seen.has(norm)) return;
    seen.add(norm);
    candidates.push({ path: norm, fromRoot });
  };

  push(input.normalizedRoot, true);
  push(input.rawPackageRoot, true);
  for (const raw of input.rawCandidates ?? []) {
    push(raw, false);
  }

  const lowerRoot = normalizePosix(input.normalizedRoot).toLowerCase();
  for (const { path: cand, fromRoot } of candidates) {
    const match = extractHomebrewCellarLocation(
      cand,
      input.env,
      input.realpath,
    );
    if (match === null) continue;
    const lowerKeg = match.kegDir.toLowerCase();
    const formulaOpt = `${match.prefix}/opt/${match.formula}`;
    const lowerOpt = formulaOpt.toLowerCase();
    // 无论候选来自 packageRoot 还是低可信 CLIS_ENTRY_ARGV1, 真实包根若含 /node_modules/ 必须严格位于 libexec/lib/node_modules/ 下
    if (lowerRoot.includes('/node_modules/')) {
      const allowedRootNm =
        lowerRoot.startsWith(`${lowerKeg}/libexec/lib/node_modules/`) ||
        lowerRoot.startsWith(`${lowerOpt}/libexec/lib/node_modules/`);
      if (!allowedRootNm) continue;
    }
    // 低可信入口线索 (argv[1] / CLIS_ENTRY_ARGV1) 必须与真实包根同属该 keg, 或经真实存在的 opt/<formula> -> kegDir 软链锚定
    if (!fromRoot) {
      const insideSameKeg =
        lowerRoot === lowerKeg || lowerRoot.startsWith(`${lowerKeg}/`);
      const insideFormulaOpt = lowerRoot.startsWith(`${lowerOpt}/`);
      if (!insideSameKeg && !insideFormulaOpt) continue;
      if (insideFormulaOpt && !insideSameKeg) {
        const realOpt = normalizePosix(
          input.realpath(formulaOpt),
        ).toLowerCase();
        const realKeg = normalizePosix(
          input.realpath(match.kegDir),
        ).toLowerCase();
        if (realOpt === lowerOpt || realOpt !== realKeg) continue;
      }
    }

    const receiptRaw = input.readText(
      input.joinPath(match.kegDir, HOMEBREW_RECEIPT_FILE),
    );
    const tap = parseHomebrewReceiptTap(receiptRaw);
    const formulaRef =
      tap !== undefined && tap.toLowerCase() !== 'homebrew/core'
        ? `${tap}/${match.formula}`
        : match.formula;

    return {
      kind: 'homebrew',
      formula: match.formula,
      ...(tap !== undefined ? { tap } : {}),
      formulaRef,
      kegDir: match.kegDir,
      prefix: match.prefix,
      reason: HOMEBREW_CELLAR_REASON,
      packageRoot: input.normalizedRoot,
    };
  }

  return null;
}
