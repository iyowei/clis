/**
 * 目标形态自动识别、相对导入图构造、确定性切片分配 (Slice 1..K) 与上轮涟漪扩展。
 */
import { existsSync, readFileSync } from 'node:fs';
import { extname, join, posix } from 'node:path';

import { assertInsideRepo, walkTargetFiles } from './fs-guard.ts';
import type { SlicePlan, TargetKind, TargetMetadata } from './types.ts';

const CODE_EXTS: ReadonlySet<string> = new Set([
  '.ts',
  '.tsx',
  '.mts',
  '.cts',
  '.js',
  '.jsx',
  '.mjs',
  '.cjs',
]);

export const TEST_FILE_RE = /\.(?:test|spec)\.(?:ts|tsx|mts|cts|js|jsx|mjs)$/;
const DOC_OR_CONTRACT_RE = /(?:\.md|\.schema\.json|package\.json)$/;

export function isTestFile(relPath: string): boolean {
  return TEST_FILE_RE.test(relPath);
}

export function isProductionCodeFile(relPath: string): boolean {
  if (relPath.endsWith('.d.ts') || relPath.endsWith('.d.mts')) return false;
  return CODE_EXTS.has(extname(relPath)) && !isTestFile(relPath);
}

export function isDocOrContractFile(relPath: string): boolean {
  return DOC_OR_CONTRACT_RE.test(relPath);
}

function resolveBinFromManifest(
  repoRoot: string,
  targetRel: string,
  bin: unknown,
): string | null {
  if (typeof bin === 'string' && bin.trim() !== '') {
    const rel = posix.normalize(posix.join(targetRel, bin.trim()));
    return existsSync(join(repoRoot, rel)) ? rel : null;
  }
  if (bin === null || typeof bin !== 'object' || Array.isArray(bin)) {
    return null;
  }
  for (const v of Object.values(bin as Record<string, unknown>)) {
    if (typeof v !== 'string' || v.trim() === '') continue;
    const rel = posix.normalize(posix.join(targetRel, v.trim()));
    if (existsSync(join(repoRoot, rel))) return rel;
  }
  return null;
}

/** 检测目标 CLI 入口路径 (用于黑盒 CLI 模糊探针) */
function detectCliEntry(
  repoRoot: string,
  targetRel: string,
  prodFiles: readonly string[],
): string | null {
  const pkgPath = join(repoRoot, targetRel, 'package.json');
  if (existsSync(pkgPath)) {
    try {
      const pkg = JSON.parse(readFileSync(pkgPath, 'utf8')) as {
        bin?: unknown;
      };
      const found = resolveBinFromManifest(repoRoot, targetRel, pkg.bin);
      if (found !== null) return found;
    } catch {
      // 忽略异常 package.json
    }
  }
  for (const rel of prodFiles) {
    const text = readFileSync(join(repoRoot, rel), 'utf8');
    if (text.includes('import.meta.main') || text.startsWith('#!')) {
      return rel;
    }
  }
  return null;
}

/** 自动识别目标类型 (skill / package / dir) 与结构画像 */
export function inspectTarget(
  repoRoot: string,
  rawTargetRel: string,
): {
  meta: TargetMetadata;
  allFiles: string[];
  prodFiles: string[];
  testFiles: string[];
  contractFiles: string[];
} {
  const targetRel = assertInsideRepo(repoRoot, rawTargetRel, '--target');
  const allFiles = walkTargetFiles(repoRoot, targetRel);
  const prodFiles = allFiles.filter(isProductionCodeFile);
  const testFiles = allFiles.filter(isTestFile);
  const contractFiles = allFiles.filter(isDocOrContractFile);

  const hasSkillDoc = existsSync(join(repoRoot, targetRel, 'SKILL.md'));
  const hasPackageJson = existsSync(join(repoRoot, targetRel, 'package.json'));
  const hasSchema = allFiles.some((f) => f.endsWith('.schema.json'));
  let kind: TargetKind = 'dir';
  if (hasSkillDoc) kind = 'skill';
  else if (hasPackageJson) kind = 'package';

  const cliEntryRel = detectCliEntry(repoRoot, targetRel, prodFiles);
  return {
    meta: {
      repoRoot,
      targetRel,
      kind,
      cliEntryRel,
      hasPackageJson,
      hasSkillDoc,
      hasSchema,
      totalSourceFiles: prodFiles.length,
      totalTestFiles: testFiles.length,
      totalDocFiles: contractFiles.length,
    },
    allFiles,
    prodFiles,
    testFiles,
    contractFiles,
  };
}

const IMPORT_SPEC_RE =
  /(?:import|export)\s+(?:type\s+)?(?:[\s\S]*?\s+from\s+)?['"]([^'"]+)['"]|import\(\s*['"]([^'"]+)['"]\s*\)|require(?:\.resolve)?\(\s*['"]([^'"]+)['"]\s*\)/g;

function resolveRelativeTarget(
  fromRel: string,
  spec: string,
  fileSet: ReadonlySet<string>,
): string | null {
  if (!spec.startsWith('.')) return null;
  const baseDir = posix.dirname(fromRel);
  const raw = posix.normalize(posix.join(baseDir, spec)).replace(/\/+$/, '');
  if (fileSet.has(raw)) return raw;
  const stem = raw.replace(/\.(?:js|mjs|jsx)$/, '');
  for (const ext of [
    '.ts',
    '.tsx',
    '.mts',
    '.js',
    '.mjs',
    '/index.ts',
    '/index.tsx',
    '/index.js',
  ]) {
    const candidate = `${stem}${ext}`;
    if (fileSet.has(candidate)) return candidate;
  }
  return null;
}

/** 构建目标目录内文件级相对导入双向邻接图 (用于切片与上轮涟漪扩展) */
export function buildRelativeImportGraph(
  repoRoot: string,
  files: readonly string[],
): {
  callees: Map<string, string[]>;
  callers: Map<string, string[]>;
} {
  const fileSet = new Set(files);
  const callees = new Map<string, string[]>();
  const callers = new Map<string, string[]>();
  for (const f of files) {
    callees.set(f, []);
    callers.set(f, []);
  }

  for (const rel of files) {
    if (!CODE_EXTS.has(extname(rel))) continue;
    const text = readFileSync(join(repoRoot, rel), 'utf8');
    const deps = new Set<string>();
    for (const m of text.matchAll(IMPORT_SPEC_RE)) {
      const spec = m[1] ?? m[2] ?? m[3] ?? '';
      const resolved = resolveRelativeTarget(rel, spec, fileSet);
      if (resolved !== null && resolved !== rel) deps.add(resolved);
    }
    const sorted = [...deps].sort();
    callees.set(rel, sorted);
    for (const dep of sorted) {
      const list = callers.get(dep) ?? [];
      list.push(rel);
      callers.set(dep, list);
    }
  }
  for (const [k, v] of callers.entries()) {
    callers.set(k, [...new Set(v)].sort());
  }
  return { callees, callers };
}

/** 计算变更文件的 1 跳直接上下游涟漪文件 (自动随下一轮注入) */
export function computeRippleFiles(
  repoRoot: string,
  allCodeFiles: readonly string[],
  changedFiles: readonly string[],
): string[] {
  if (changedFiles.length === 0) return [];
  const { callees, callers } = buildRelativeImportGraph(repoRoot, allCodeFiles);
  const changedSet = new Set(changedFiles);
  const ripple = new Set<string>();
  for (const f of changedFiles) {
    for (const c of callers.get(f) ?? []) {
      if (!changedSet.has(c)) ripple.add(c);
    }
    for (const c of callees.get(f) ?? []) {
      if (!changedSet.has(c)) ripple.add(c);
    }
  }
  return [...ripple].sort();
}

/** 按目录与导入拓扑将目标确定性划分为 1..6 个均衡切片, 每个切片自动附带对应伴生测试与契约文件 */
export function buildDeterministicSlices(
  repoRoot: string,
  prodFiles: readonly string[],
  testFiles: readonly string[],
  contractFiles: readonly string[],
): SlicePlan[] {
  const allCode = [...prodFiles, ...testFiles];
  const { callees } = buildRelativeImportGraph(repoRoot, allCode);

  // 为每个生产文件反查测试覆盖归属
  const testsByProd = new Map<string, Set<string>>();
  for (const t of testFiles) {
    const tDeps = callees.get(t) ?? [];
    for (const dep of tDeps) {
      const s = testsByProd.get(dep) ?? new Set<string>();
      s.add(t);
      testsByProd.set(dep, s);
    }
    const stem = posix.basename(t).replace(TEST_FILE_RE, '');
    for (const p of prodFiles) {
      if (posix.basename(p).replace(extname(p), '') === stem) {
        const s = testsByProd.get(p) ?? new Set<string>();
        s.add(t);
        testsByProd.set(p, s);
      }
    }
  }

  const sortedProd = [...prodFiles].sort();
  if (sortedProd.length === 0) {
    const all = [...testFiles, ...contractFiles].sort();
    return [
      {
        sliceIndex: 1,
        label: 'contracts-and-tests',
        sourceFiles: [],
        testFiles: [...testFiles].sort(),
        contractFiles: [...contractFiles].sort(),
        allFiles: all,
      },
    ];
  }

  const desiredCodeSlices = Math.min(
    5,
    Math.max(1, Math.ceil(sortedProd.length / 4)),
  );
  const chunkSize = Math.ceil(sortedProd.length / desiredCodeSlices);
  const slices: SlicePlan[] = [];

  for (let idx = 0; idx < desiredCodeSlices; idx += 1) {
    const start = idx * chunkSize;
    const chunk = sortedProd.slice(start, start + chunkSize);
    if (chunk.length === 0) continue;
    const relatedTests = new Set<string>();
    for (const p of chunk) {
      for (const t of testsByProd.get(p) ?? []) relatedTests.add(t);
    }
    const sliceTests = [...relatedTests].sort();
    const firstStem = posix.basename(chunk[0]!).replace(extname(chunk[0]!), '');
    const lastStem = posix
      .basename(chunk[chunk.length - 1]!)
      .replace(extname(chunk[chunk.length - 1]!), '');
    const label = chunk.length === 1 ? firstStem : `${firstStem}..${lastStem}`;
    const coreContracts = contractFiles.filter(
      (f) =>
        f.endsWith('/SKILL.md') ||
        f.endsWith('/package.json') ||
        f.endsWith('.schema.json'),
    );
    slices.push({
      sliceIndex: slices.length + 1,
      label,
      sourceFiles: chunk,
      testFiles: sliceTests,
      contractFiles: coreContracts,
      allFiles: [
        ...new Set([...chunk, ...sliceTests, ...coreContracts]),
      ].sort(),
    });
  }

  // 当存在多个代码切片且含文档/测试契约时, 额外设立收口切片覆盖全量契约与未映射测试
  if (
    slices.length >= 2 &&
    (contractFiles.length > 0 || testFiles.length > 0)
  ) {
    const mappedTests = new Set(slices.flatMap((s) => s.testFiles));
    const orphanTests = testFiles.filter((t) => !mappedTests.has(t));
    const endTests =
      orphanTests.length > 0 ? [...orphanTests].sort() : [...testFiles].sort();
    slices.push({
      sliceIndex: slices.length + 1,
      label: 'contracts-e2e-and-cross-slice',
      sourceFiles: [],
      testFiles: endTests,
      contractFiles: [...contractFiles].sort(),
      allFiles: [...new Set([...endTests, ...contractFiles])].sort(),
    });
  }

  return slices;
}
