/**
 * 落盘新包社区级规范、仓级挂载、消费方构建隔离与真实打包干跑体检器。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import {
  checkRootDocRegistrations,
  hasMarkdownLinkToPkgReadme,
  stripFencedCode,
} from './doc-link-lint.ts';
import {
  deriveDomainLeakTerms,
  findMatchedTerms,
  stripReadmeAllowedRefs,
  stripSourceComments,
} from './domain-terms.ts';
import { walkFilesUnder, walkPackageSourceFiles } from './fs-utils.ts';
import type { WorkspaceGraph } from './types.ts';

export { hasMarkdownLinkToPkgReadme, stripFencedCode };

export interface PackageLintOptions {
  /** 是否运行真实 `npm pack --dry-run --json` 检验 dist/ 打包可达性 (需先完成 build) */
  verifyPack?: boolean;
}

function normalizeFilesList(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter((item): item is string => typeof item === 'string');
}

function isPlainObj(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === 'object' && !Array.isArray(v);
}

function tryReadJsonObj(
  absPath: string,
  label: string,
  violations: string[],
): Record<string, unknown> | null {
  try {
    const parsed = JSON.parse(readFileSync(absPath, 'utf8')) as unknown;
    if (!isPlainObj(parsed)) {
      violations.push(`${label} JSON 解析失败: 顶层必须为对象`);
      return null;
    }
    return parsed;
  } catch (err) {
    violations.push(
      `${label} JSON 解析失败: ${err instanceof Error ? err.message : String(err)}`,
    );
    return null;
  }
}

function hasValidBuildTsconfig(
  tsBuildPath: string,
  pkgDirRel: string,
  violations: string[],
): void {
  if (!existsSync(tsBuildPath)) {
    violations.push(`${pkgDirRel} 缺少 tsconfig.build.json`);
    return;
  }
  const tsBuild = tryReadJsonObj(
    tsBuildPath,
    `${pkgDirRel}/tsconfig.build.json`,
    violations,
  );
  if (tsBuild === null) return;
  const compilerOptions = isPlainObj(tsBuild.compilerOptions)
    ? tsBuild.compilerOptions
    : undefined;
  const paths = compilerOptions?.paths;
  if (!isPlainObj(paths) || Object.keys(paths).length > 0) {
    violations.push(
      `${pkgDirRel}/tsconfig.build.json compilerOptions.paths 必须显式设为 {}, 防止引用其他工作区库时触发 TS6059`,
    );
  }
  if (compilerOptions?.noEmitOnError !== true) {
    violations.push(
      `${pkgDirRel}/tsconfig.build.json 须设 "noEmitOnError": true 防失败时向源码目录溢出脏 .d.ts`,
    );
  }
}

const EXACT_SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;

function isDistArtifactPath(p: unknown, ext: '.js' | '.d.ts'): boolean {
  if (typeof p !== 'string') return false;
  const clean = p.replace(/^\.\//, '');
  return clean.startsWith('dist/') && clean.endsWith(ext);
}

function checkExportsAndManifest(
  pkgDirRel: string,
  manifest: Record<string, unknown>,
  violations: string[],
): void {
  if (manifest.private !== true) {
    violations.push(`${pkgDirRel}/package.json 必须默认标为 "private": true`);
  }
  if (manifest.clisRole !== 'shared-lib') {
    violations.push(
      `${pkgDirRel}/package.json 须声明 "clisRole": "shared-lib"`,
    );
  }
  if (manifest.bin !== undefined) {
    violations.push(`${pkgDirRel} 抽离的是共享库包, 不得声明 bin 字段`);
  }
  if (manifest.sideEffects !== false) {
    violations.push(`${pkgDirRel}/package.json 必须声明 "sideEffects": false`);
  }
  if (manifest.type !== 'module') {
    violations.push(`${pkgDirRel}/package.json 必须声明 "type": "module"`);
  }
  if (!isDistArtifactPath(manifest.main, '.js')) {
    violations.push(
      `${pkgDirRel}/package.json 须声明指向构建产物的 "main": "./dist/index.js" (禁直接指源码)`,
    );
  }
  if (!isDistArtifactPath(manifest.types, '.d.ts')) {
    violations.push(
      `${pkgDirRel}/package.json 须声明指向声明产物的 "types": "./dist/index.d.ts"`,
    );
  }

  const rootExp = isPlainObj(manifest.exports) ? manifest.exports['.'] : null;
  if (!isPlainObj(rootExp)) {
    violations.push(
      `${pkgDirRel}/package.json exports["."] 须为包含 types 与 default/import 产物路径的对象`,
    );
  } else {
    if (!isDistArtifactPath(rootExp.default ?? rootExp.import, '.js')) {
      violations.push(
        `${pkgDirRel}/package.json exports["."] 的 default/import 须指向 dist/*.js 构建产物`,
      );
    }
    if (!isDistArtifactPath(rootExp.types, '.d.ts')) {
      violations.push(
        `${pkgDirRel}/package.json exports["."].types 须指向 dist/*.d.ts 声明产物`,
      );
    }
  }

  const files = normalizeFilesList(manifest.files);
  if (
    !files.some(
      (f) => f === 'dist' || f === 'dist/' || f === 'dist/**' || f === './dist',
    )
  ) {
    violations.push(
      `${pkgDirRel}/package.json 必须声明 "files": ["dist"], 否则受根 .gitignore 影响 npm pack 会丢弃全部构建产物`,
    );
  }

  const scripts = isPlainObj(manifest.scripts) ? manifest.scripts : {};
  for (const req of ['build', 'typecheck', 'test']) {
    if (typeof scripts[req] !== 'string') {
      violations.push(`${pkgDirRel}/package.json 缺少 scripts.${req}`);
    }
  }
}

function checkWorkspaceMountAndConsumers(
  repoRoot: string,
  graph: WorkspaceGraph,
  pkgDirRel: string,
  pkgName: string,
  isPrivate: boolean,
  violations: string[],
): void {
  const rootTsconfigPath = join(repoRoot, 'tsconfig.json');
  if (existsSync(rootTsconfigPath) && pkgName !== '') {
    const rootTsText = readFileSync(rootTsconfigPath, 'utf8');
    if (
      /"paths"\s*:/.test(rootTsText) &&
      !rootTsText.includes(`"${pkgName}"`)
    ) {
      violations.push(`根 tsconfig.json paths 尚未登记 "${pkgName}"`);
    }
  }
  if (
    pkgName !== '' &&
    !existsSync(join(repoRoot, 'node_modules', ...pkgName.split('/')))
  ) {
    violations.push(
      `node_modules/${pkgName} 工作区软链缺失, 请执行 bun install 建立工作区链接`,
    );
  }

  const tmPath = join(
    repoRoot,
    'packages/create-clis/scripts/template-manifest.ts',
  );
  if (existsSync(tmPath)) {
    const tmText = readFileSync(tmPath, 'utf8');
    const normalizedDir = pkgDirRel.endsWith('/') ? pkgDirRel : `${pkgDirRel}/`;
    if (!tmText.includes(normalizedDir) && !tmText.includes(pkgDirRel)) {
      violations.push(
        `packages/create-clis/scripts/template-manifest.ts 尚未登记 ${normalizedDir}`,
      );
    }
  }
  if (pkgName === '') return;

  const cleanPkgDir = pkgDirRel.replace(/^\.\//, '').replace(/\/+$/, '');
  checkRootDocRegistrations(
    repoRoot,
    cleanPkgDir,
    pkgName,
    isPrivate,
    violations,
  );
  for (const existing of graph.existingViolations) {
    violations.push(`依赖拓扑违规: ${existing}`);
  }

  for (const node of graph.packages) {
    if (!node.internalDeps.includes(pkgName)) continue;
    const cPkg = tryReadJsonObj(
      join(repoRoot, node.dir, 'package.json'),
      `${node.dir}/package.json`,
      violations,
    );
    if (cPkg !== null) {
      for (const field of [
        'dependencies',
        'devDependencies',
        'peerDependencies',
        'optionalDependencies',
      ] as const) {
        const bag = isPlainObj(cPkg[field]) ? cPkg[field] : undefined;
        const depVer = bag?.[pkgName];
        if (typeof depVer === 'string' && !EXACT_SEMVER_RE.test(depVer)) {
          violations.push(
            `${node.dir}/package.json (${field}) 必须使用精确 semver 引用 ${pkgName} (当前 "${depVer}", 禁止 workspace:/file:/^/~)`,
          );
        }
      }
    }
    const consumerBuildCfg = join(repoRoot, node.dir, 'tsconfig.build.json');
    if (existsSync(consumerBuildCfg)) {
      hasValidBuildTsconfig(consumerBuildCfg, node.dir, violations);
    }
  }
}

function verifyNpmPackDryRun(
  pkgAbs: string,
  pkgDirRel: string,
  violations: string[],
): void {
  const res = spawnSync('npm', ['pack', '--dry-run', '--json'], {
    cwd: pkgAbs,
    encoding: 'utf8',
    shell: process.platform === 'win32',
    timeout: 60_000,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (res.status !== 0) {
    const errMsg = (res.error?.message ?? res.stderr ?? '').trim();
    violations.push(`${pkgDirRel} npm pack --dry-run 执行失败: ${errMsg}`);
    return;
  }
  try {
    const parsed = JSON.parse(res.stdout) as Array<{
      files?: Array<{ path?: string }>;
    }>;
    const packed = (parsed[0]?.files ?? [])
      .map((f) => f.path)
      .filter((p): p is string => typeof p === 'string');
    const hasJs = packed.some(
      (p) => p.startsWith('dist/') && p.endsWith('.js'),
    );
    const hasDts = packed.some(
      (p) => p.startsWith('dist/') && p.endsWith('.d.ts'),
    );
    if (!hasJs || !hasDts) {
      violations.push(
        `${pkgDirRel} npm pack --dry-run 产物缺少 dist/*.js 或 dist/*.d.ts (实际打包: ${packed.join(', ')})`,
      );
    }
  } catch {
    violations.push(`${pkgDirRel} npm pack --dry-run JSON 输出解析失败`);
  }
}

/** 落盘后对实际新建包、深层源码防泄漏、仓级挂载与外部可打包性执行确定性体检 */
export function lintExtractedPackage(
  repoRoot: string,
  graph: WorkspaceGraph,
  pkgDirRel: string,
  options: PackageLintOptions = {},
): { passed: boolean; violations: string[] } {
  const violations: string[] = [];
  const pkgAbs = join(repoRoot, pkgDirRel);
  const manifestPath = join(pkgAbs, 'package.json');
  if (!existsSync(manifestPath)) {
    return { passed: false, violations: [`缺少 ${pkgDirRel}/package.json`] };
  }

  const manifest = tryReadJsonObj(
    manifestPath,
    `${pkgDirRel}/package.json`,
    violations,
  );
  if (manifest === null) return { passed: false, violations };
  const pkgName = typeof manifest.name === 'string' ? manifest.name : '';

  checkExportsAndManifest(pkgDirRel, manifest, violations);
  hasValidBuildTsconfig(
    join(pkgAbs, 'tsconfig.build.json'),
    pkgDirRel,
    violations,
  );

  const domainTerms = deriveDomainLeakTerms(graph);
  const srcRel = `${pkgDirRel.replace(/\/+$/, '')}/src`;
  if (!existsSync(join(pkgAbs, 'src'))) {
    violations.push(`${pkgDirRel} 缺少 src/ 目录`);
  } else {
    const testFileRe = /\.(?:test|spec)\.(?:ts|tsx|mts|js|mjs)$/;
    if (
      walkFilesUnder(repoRoot, srcRel, (r) => testFileRe.test(r)).length === 0
    ) {
      violations.push(
        `${pkgDirRel}/src/ 至少须包含 1 个独立单元测试 (**/*.test.ts)`,
      );
    }
    for (const relFile of walkPackageSourceFiles(repoRoot, srcRel)) {
      const rawCode = readFileSync(join(repoRoot, relFile), 'utf8');
      const leaks = findMatchedTerms(stripSourceComments(rawCode), domainTerms);
      if (leaks.length > 0) {
        violations.push(`${relFile} 仍残留原业务领域词 (${leaks.join(', ')})`);
      }
    }
  }

  const readmePath = join(pkgAbs, 'README.md');
  if (!existsSync(readmePath)) {
    violations.push(`${pkgDirRel} 缺少社区化 README.md`);
  } else {
    const readmeText = stripReadmeAllowedRefs(
      readFileSync(readmePath, 'utf8'),
      graph,
      pkgName,
      manifest.private === true,
    );
    const leaks = findMatchedTerms(readmeText, domainTerms);
    if (leaks.length > 0) {
      violations.push(
        `${pkgDirRel}/README.md 仍残留原业务领域词 (${leaks.join(', ')})`,
      );
    }
  }

  checkWorkspaceMountAndConsumers(
    repoRoot,
    graph,
    pkgDirRel,
    pkgName,
    manifest.private === true,
    violations,
  );
  if (options.verifyPack === true)
    verifyNpmPackDryRun(pkgAbs, pkgDirRel, violations);
  return { passed: violations.length === 0, violations };
}
