/**
 * Homebrew 离线捆绑包纯 JS 安全审计与注册表依赖协议校验器 (纯离线、零外部进程)。
 *
 * 审计口径:
 * 1. `package.json` 身份匹配 (`name`/`version`)、`bin/bunfig.toml` 与入口存在、`dist/manifest.json` 摘要一致;
 * 2. 所有已声明运行期依赖均实际落盘在 `node_modules/<dep>/package.json`;
 * 3. 零符号链接/特殊文件、零原生二进制 (仅 `allowNativeScopes` 声明的 scope 目录例外) (扩展名白名单 + ELF/Mach-O/Fat Mach-O/PE 魔数探测)、
 *    零 `binding.gyp` / `gypfile: true`、零依赖安装期生命周期脚本 (`preinstall`/`install`/`postinstall`)。
 */
import {
  closeSync,
  existsSync,
  lstatSync,
  openSync,
  readFileSync,
  readSync,
  readdirSync,
} from 'node:fs';
import { extname, join } from 'node:path';

import { computeSha256Hex } from './homebrew-formula-core.ts';

const SAFE_DEP_NAME_RE = /^(?:@[a-z0-9][a-z0-9._-]*\/)?[a-z0-9][a-z0-9._-]*$/;
const SAFE_SEMVER_SPEC_RE = /^[0-9A-Za-z.*^~><=| -]+$/;
const UNSAFE_SPEC_PREFIX_RE =
  /^(?:file:|link:|git:|git\+|https?:|github:|gitlab:|bitbucket:|workspace:|catalog:|patch:|portal:|ssh:|ftp:)/i;
const NATIVE_EXTS: ReadonlySet<string> = new Set([
  '.node',
  '.so',
  '.dylib',
  '.dll',
  '.exe',
  '.pyd',
  '.o',
  '.a',
  '.lib',
  '.obj',
  '.sl',
  '.bundle',
]);
const INSTALL_LIFECYCLE_KEYS = [
  'preinstall',
  'install',
  'postinstall',
] as const;

export interface OfflineBundleAuditReport {
  fileCount: number;
  dirCount: number;
  packageCount: number;
  totalBytes: number;
  runtimeDeps: string[];
}

function isSafeDepSpec(raw: unknown): boolean {
  if (typeof raw !== 'string') return false;
  const spec = raw.trim();
  if (
    spec === '' ||
    /[\0\r\n]/.test(spec) ||
    UNSAFE_SPEC_PREFIX_RE.test(spec)
  ) {
    return false;
  }
  if (spec.startsWith('npm:')) {
    const rest = spec.slice(4);
    const atIdx = rest.lastIndexOf('@');
    const aliasPkg = atIdx > 0 ? rest.slice(0, atIdx) : rest;
    const aliasVer = atIdx > 0 ? rest.slice(atIdx + 1) : '';
    if (!SAFE_DEP_NAME_RE.test(aliasPkg)) return false;
    return aliasVer === '' || SAFE_SEMVER_SPEC_RE.test(aliasVer);
  }
  return SAFE_SEMVER_SPEC_RE.test(spec);
}

/** 校验解包 `package.json` 的 `dependencies` 仅含合法注册表包名与版本范围 */
export function assertSafeRegistryDependencies(deps: unknown): void {
  if (deps === undefined || deps === null) return;
  if (typeof deps !== 'object' || Array.isArray(deps)) {
    throw new Error('package.json dependencies 字段格式无效');
  }
  for (const [name, spec] of Object.entries(deps as Record<string, unknown>)) {
    if (
      !SAFE_DEP_NAME_RE.test(name) ||
      name.split('/').some((seg) => seg === '.' || seg === '..')
    ) {
      throw new Error(`拒绝非法依赖包名: "${name}"`);
    }
    if (!isSafeDepSpec(spec)) {
      throw new Error(
        `拒绝非注册表或不安全的依赖声明: ${name}@${String(spec)}`,
      );
    }
  }
}

function isPeBinary(fd: number, head: Buffer, size: number): boolean {
  if (head[0] !== 0x4d || head[1] !== 0x5a || head.byteLength < 64) {
    return false;
  }
  const peOffset = head.readUInt32LE(60);
  if (peOffset < 64 || peOffset + 4 > size) return false;
  const sig = Buffer.alloc(4);
  return (
    readSync(fd, sig, 0, 4, peOffset) === 4 &&
    sig.toString('hex') === '50450000'
  );
}

/** 经文件头魔数识别 ELF / Mach-O / Universal Mach-O / Windows PE 原生可执行或动态库 */
export function detectNativeBinaryMagic(
  absPath: string,
  size: number,
): string | null {
  if (size < 4) return null;
  const fd = openSync(absPath, 'r');
  try {
    const headLen = Math.min(64, size);
    const head = Buffer.alloc(headLen);
    const got = readSync(fd, head, 0, headLen, 0);
    if (got < 4) return null;
    const m = head.subarray(0, 4).toString('hex');
    if (m === '7f454c46') return 'ELF';
    if (
      m === 'feedface' ||
      m === 'cefaedfe' ||
      m === 'feedfacf' ||
      m === 'cffaedfe'
    ) {
      return 'Mach-O';
    }
    if ((m === 'cafebabe' || m === 'bebafeca') && got >= 8) {
      const nfat =
        m === 'cafebabe' ? head.readUInt32BE(4) : head.readUInt32LE(4);
      if (nfat >= 1 && nfat <= 31) return 'Mach-O-Fat';
    }
    if (isPeBinary(fd, head.subarray(0, got), size)) return 'PE';
    return null;
  } finally {
    closeSync(fd);
  }
}

const SAFE_DIST_FILE_RE = /^[A-Za-z0-9._-]+(?:\/[A-Za-z0-9._-]+)*$/;

function auditDistManifestIntegrity(
  packageDir: string,
  distFile: string,
  violations: string[],
): void {
  if (!SAFE_DIST_FILE_RE.test(distFile) || distFile.split('/').includes('..')) {
    violations.push(`非法的构建主产物路径 distFile: "${distFile}"`);
    return;
  }
  const manifestPath = join(packageDir, 'dist', 'manifest.json');
  if (!existsSync(manifestPath)) {
    violations.push('缺少产物清单 dist/manifest.json');
    return;
  }
  let parsed: Record<string, unknown>;
  try {
    parsed = JSON.parse(readFileSync(manifestPath, 'utf8')) as Record<
      string,
      unknown
    >;
  } catch {
    violations.push('产物清单 dist/manifest.json 不是合法 JSON');
    return;
  }
  if (parsed.schemaVersion !== 1 || typeof parsed.cliSha256 !== 'string') {
    violations.push(
      '产物清单 dist/manifest.json 缺少 schemaVersion=1 或 cliSha256',
    );
    return;
  }
  const entryPath = join(packageDir, 'dist', distFile);
  if (!existsSync(entryPath)) {
    violations.push(`缺少主构建产物 dist/${distFile}`);
    return;
  }
  const actual = computeSha256Hex(readFileSync(entryPath));
  if (actual !== parsed.cliSha256) {
    violations.push(`dist/${distFile} SHA-256 与 dist/manifest.json 记录不符`);
  }
}

function auditDependencyPackageJson(
  absPath: string,
  relPath: string,
  violations: string[],
): void {
  let pkg: Record<string, unknown>;
  try {
    pkg = JSON.parse(readFileSync(absPath, 'utf8')) as Record<string, unknown>;
  } catch {
    return;
  }
  if (pkg.gypfile === true) {
    violations.push(`依赖声明了原生构建 gypfile=true: ${relPath}`);
  }
  const scripts = pkg.scripts;
  if (
    scripts === null ||
    typeof scripts !== 'object' ||
    Array.isArray(scripts)
  ) {
    return;
  }
  const rec = scripts as Record<string, unknown>;
  for (const key of INSTALL_LIFECYCLE_KEYS) {
    const val = rec[key];
    if (typeof val === 'string' && val.trim() !== '') {
      violations.push(`依赖声明了安装期生命周期脚本 ${key}: ${relPath}`);
    }
  }
}

function auditFileEntry(
  abs: string,
  rel: string,
  name: string,
  size: number,
  violations: string[],
  allowNative: boolean,
): boolean {
  const lowerName = name.toLowerCase();
  if (lowerName === 'binding.gyp') {
    violations.push(`检测到原生构建脚本 binding.gyp: ${rel}`);
  }
  if (!allowNative) {
    if (NATIVE_EXTS.has(extname(lowerName))) {
      violations.push(`检测到原生二进制文件扩展名: ${rel}`);
    }
    const magic = detectNativeBinaryMagic(abs, size);
    if (magic !== null) {
      violations.push(`检测到原生二进制魔数 (${magic}): ${rel}`);
    }
  }
  if (rel.startsWith('node_modules/') && name === 'package.json') {
    auditDependencyPackageJson(abs, rel, violations);
    return true;
  }
  return false;
}

/** 严格审计离线捆绑包目录树: 纯 JS 零原生二进制、零安装脚本、零符号链接且构建摘要完整 */
export function auditPureJsBundleTree(input: {
  packageDir: string;
  expectedPackageName: string;
  expectedVersion: string;
  expectedBinRel: string;
  expectedDistFile?: string;
  expectedRuntimeDeps: readonly string[];
  /** 允许携带原生预编译二进制的 npm scope (如 `@img`), 仅放行 `node_modules/<scope>/` 下的原生文件, 其余口径不变 */
  allowNativeScopes?: readonly string[];
}): OfflineBundleAuditReport {
  const { packageDir } = input;
  const nativePrefixes = (input.allowNativeScopes ?? []).map(
    (scope) => `node_modules/${scope}/`,
  );
  const violations: string[] = [];

  const rootPkgPath = join(packageDir, 'package.json');
  if (!existsSync(rootPkgPath)) {
    throw new Error('离线捆绑包根目录缺少 package.json');
  }
  let rootPkg: {
    name?: unknown;
    version?: unknown;
    dependencies?: unknown;
  };
  try {
    rootPkg = JSON.parse(readFileSync(rootPkgPath, 'utf8')) as {
      name?: unknown;
      version?: unknown;
      dependencies?: unknown;
    };
  } catch {
    throw new Error('离线捆绑包根目录 package.json 不是合法 JSON');
  }
  if (rootPkg.name !== input.expectedPackageName) {
    violations.push(
      `package.json name 不匹配 (期望 ${input.expectedPackageName}, 实际 ${String(rootPkg.name)})`,
    );
  }
  if (rootPkg.version !== input.expectedVersion) {
    violations.push(
      `package.json version 不匹配 (期望 ${input.expectedVersion}, 实际 ${String(rootPkg.version)})`,
    );
  }
  auditDependencyPackageJson(rootPkgPath, 'package.json', violations);
  if (!existsSync(join(packageDir, 'bin', 'bunfig.toml'))) {
    violations.push('缺少隔离配置 bin/bunfig.toml');
  }
  if (!existsSync(join(packageDir, input.expectedBinRel))) {
    violations.push(`缺少 CLI 入口文件 ${input.expectedBinRel}`);
  }
  auditDistManifestIntegrity(
    packageDir,
    input.expectedDistFile ?? 'cli.js',
    violations,
  );

  const requiredDeps = new Set<string>(input.expectedRuntimeDeps);
  if (
    rootPkg.dependencies !== null &&
    typeof rootPkg.dependencies === 'object' &&
    !Array.isArray(rootPkg.dependencies)
  ) {
    for (const dep of Object.keys(
      rootPkg.dependencies as Record<string, unknown>,
    )) {
      requiredDeps.add(dep);
    }
  }
  for (const dep of requiredDeps) {
    if (!existsSync(join(packageDir, 'node_modules', dep, 'package.json'))) {
      violations.push(`node_modules 缺少已声明运行期依赖: ${dep}`);
    }
  }

  let fileCount = 0;
  let dirCount = 0;
  let packageCount = 0;
  let totalBytes = 0;

  const walk = (dir: string, relDir: string): void => {
    for (const ent of readdirSync(dir, { withFileTypes: true })) {
      const abs = join(dir, ent.name);
      const rel = relDir === '' ? ent.name : `${relDir}/${ent.name}`;
      const st = lstatSync(abs);
      if (st.isSymbolicLink()) {
        violations.push(`离线捆绑包禁止包含符号链接: ${rel}`);
        continue;
      }
      if (st.isDirectory()) {
        dirCount += 1;
        walk(abs, rel);
        continue;
      }
      if (!st.isFile()) {
        violations.push(`离线捆绑包禁止包含非普通文件: ${rel}`);
        continue;
      }
      fileCount += 1;
      totalBytes += st.size;
      const allowNative = nativePrefixes.some((prefix) =>
        rel.startsWith(prefix),
      );
      if (
        auditFileEntry(abs, rel, ent.name, st.size, violations, allowNative)
      ) {
        packageCount += 1;
      }
    }
  };
  walk(packageDir, '');

  if (violations.length > 0) {
    const preview = violations
      .slice(0, 15)
      .map((v) => `  - ${v}`)
      .join('\n');
    const more =
      violations.length > 15 ? `\n  ... 另有 ${violations.length - 15} 项` : '';
    throw new Error(
      `离线捆绑包纯 JS 安全审计未通过 (${violations.length} 项违规):\n${preview}${more}`,
    );
  }
  return {
    fileCount,
    dirCount,
    packageCount,
    totalBytes,
    runtimeDeps: [...requiredDeps].sort(),
  };
}
