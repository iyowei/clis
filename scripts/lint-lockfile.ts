/**
 * 锁文件一致性静态闸门 (本地 5ms 离线对齐 GitHub Actions 的 `bun install --frozen-lockfile`):
 * 触发方: `scripts/ci.ts` (`lint:lockfile` 并行只读闸门) 或手动执行。
 *
 * 检查范围:
 * - 根 `bun.lock` 存在且为合法 JSONC (含 `workspaces` 映射);
 * - 根 `package.json` (`""`) 与全部 `workspaces` 包在 `bun.lock` 中一一对应 (无新增漏装、无已删残留);
 * - 每个工作区的 `name` / `version` / `bin` / `dependencies` / `devDependencies` / `peerDependencies` / `optionalDependencies`
 *   与 `bun.lock` 声明完全一致 (拦截改完 `package.json` 或拉取 `semantic-release` 版本提交后忘跑 `bun install`)。
 *
 * 用法: bun scripts/lint-lockfile.ts
 * 退出码: 0 全绿; 1 检出漂移。
 */
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { listWorkspacePackages } from './lib/workspace.ts';
import { REPO_ROOT } from './lint-doc-shared.ts';

export interface LockfileIssue {
  workspace: string;
  field: string;
  message: string;
}

const DEP_FIELDS = [
  'dependencies',
  'devDependencies',
  'peerDependencies',
  'optionalDependencies',
] as const;

type PlainRecord = Record<string, unknown>;

function isPlainObject(value: unknown): value is PlainRecord {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

/** 规范化依赖表 (忽略空对象, 按键排序便于稳定比对) */
function normalizeStringMap(
  value: unknown,
): Record<string, string> | undefined {
  if (!isPlainObject(value)) return undefined;
  const keys = Object.keys(value).sort();
  if (keys.length === 0) return undefined;
  const out: Record<string, string> = {};
  for (const key of keys) {
    const item = value[key];
    if (typeof item === 'string') out[key] = item;
  }
  return Object.keys(out).length === 0 ? undefined : out;
}

/** 规范化 bin 字段 (兼容 string 或 Record<string, string>) */
function normalizeBin(
  value: unknown,
): string | Record<string, string> | undefined {
  if (typeof value === 'string') return value;
  return normalizeStringMap(value);
}

/** 比对单个工作区的 manifest 与 bun.lock 记录 */
function diffWorkspaceEntry(
  wsKey: string,
  manifest: PlainRecord,
  lockEntry: PlainRecord,
  issues: LockfileIssue[],
): void {
  const label = wsKey === '' ? '<root>' : wsKey;

  const pkgName = typeof manifest.name === 'string' ? manifest.name : undefined;
  const lockName =
    typeof lockEntry.name === 'string' ? lockEntry.name : undefined;
  if (pkgName !== lockName) {
    issues.push({
      workspace: label,
      field: 'name',
      message: `package.json (${String(pkgName)}) 与 bun.lock (${String(lockName)}) 不一致`,
    });
  }

  const pkgVer =
    typeof manifest.version === 'string' ? manifest.version : undefined;
  const lockVer =
    typeof lockEntry.version === 'string' ? lockEntry.version : undefined;
  if (pkgVer !== lockVer) {
    issues.push({
      workspace: label,
      field: 'version',
      message: `package.json (${String(pkgVer)}) 与 bun.lock (${String(lockVer)}) 不一致`,
    });
  }

  const pkgBin = normalizeBin(manifest.bin);
  const lockBin = normalizeBin(lockEntry.bin);
  if (JSON.stringify(pkgBin) !== JSON.stringify(lockBin)) {
    issues.push({
      workspace: label,
      field: 'bin',
      message: `package.json (${JSON.stringify(pkgBin)}) 与 bun.lock (${JSON.stringify(lockBin)}) 不一致`,
    });
  }

  for (const field of DEP_FIELDS) {
    const pkgMap = normalizeStringMap(manifest[field]);
    const lockMap = normalizeStringMap(lockEntry[field]);
    if (JSON.stringify(pkgMap) === JSON.stringify(lockMap)) continue;
    const allKeys = new Set([
      ...Object.keys(pkgMap ?? {}),
      ...Object.keys(lockMap ?? {}),
    ]);
    for (const dep of [...allKeys].sort()) {
      const pv = pkgMap?.[dep];
      const lv = lockMap?.[dep];
      if (pv !== lv) {
        issues.push({
          workspace: label,
          field: `${field}.${dep}`,
          message: `package.json (${String(pv)}) 与 bun.lock (${String(lv)}) 不一致`,
        });
      }
    }
  }
}

/** 校验根与全部工作区 package.json 是否与 bun.lock 同步 (纯只读、离线) */
export function checkLockfileConsistency(
  root: string = REPO_ROOT,
): LockfileIssue[] {
  const lockPath = join(root, 'bun.lock');
  if (!existsSync(lockPath)) {
    return [
      {
        workspace: '<root>',
        field: 'bun.lock',
        message: '缺少 bun.lock, 请执行 bun install 生成锁文件',
      },
    ];
  }

  let parsedLock: unknown;
  try {
    parsedLock = Bun.JSONC.parse(readFileSync(lockPath, 'utf8'));
  } catch (error) {
    return [
      {
        workspace: '<root>',
        field: 'bun.lock',
        message: `bun.lock 解析失败: ${error instanceof Error ? error.message : String(error)}`,
      },
    ];
  }

  if (!isPlainObject(parsedLock) || !isPlainObject(parsedLock.workspaces)) {
    return [
      {
        workspace: '<root>',
        field: 'bun.lock',
        message: 'bun.lock 缺少顶层 workspaces 对象',
      },
    ];
  }

  const lockWorkspaces = parsedLock.workspaces;
  const rootManifest = JSON.parse(
    readFileSync(join(root, 'package.json'), 'utf8'),
  ) as PlainRecord;

  const expected = new Map<string, PlainRecord>([['', rootManifest]]);
  for (const pkg of listWorkspacePackages(root)) {
    expected.set(pkg.dir.replaceAll('\\', '/'), pkg.manifest);
  }

  const issues: LockfileIssue[] = [];
  for (const [wsKey, manifest] of expected) {
    const lockEntry = lockWorkspaces[wsKey];
    if (!isPlainObject(lockEntry)) {
      issues.push({
        workspace: wsKey === '' ? '<root>' : wsKey,
        field: 'workspace',
        message: '工作区未登记在 bun.lock.workspaces 中',
      });
      continue;
    }
    diffWorkspaceEntry(wsKey, manifest, lockEntry, issues);
  }

  for (const wsKey of Object.keys(lockWorkspaces).sort()) {
    if (!expected.has(wsKey)) {
      issues.push({
        workspace: wsKey === '' ? '<root>' : wsKey,
        field: 'workspace',
        message: '工作区已不存在于磁盘, 仍残留在 bun.lock.workspaces 中',
      });
    }
  }

  return issues;
}

/** 校验根 `.npmrc` 与 `.github/workflows/release.yml` 禁用 npm lockfile 与 workspaces-update (防发布升版触发 ETARGET) */
export function checkReleaseNpmIsolation(
  root: string = REPO_ROOT,
): LockfileIssue[] {
  const issues: LockfileIssue[] = [];
  const npmrcPath = join(root, '.npmrc');
  if (!existsSync(npmrcPath)) {
    issues.push({
      workspace: '<root>',
      field: '.npmrc',
      message:
        '缺少仓库根 .npmrc (须声明 package-lock=false 与 workspaces-update=false)',
    });
  } else {
    const npmrcText = readFileSync(npmrcPath, 'utf8');
    if (!/^\s*package-lock\s*=\s*false\s*$/m.test(npmrcText)) {
      issues.push({
        workspace: '<root>',
        field: '.npmrc',
        message:
          '缺少 package-lock=false (防 npm 操作产出脏 package-lock.json)',
      });
    }
    if (!/^\s*workspaces-update\s*=\s*false\s*$/m.test(npmrcText)) {
      issues.push({
        workspace: '<root>',
        field: '.npmrc',
        message:
          '缺少 workspaces-update=false (防 npm v11 子包升版触发 Arborist reify / ETARGET)',
      });
    }
  }

  const releaseYmlPath = join(root, '.github', 'workflows', 'release.yml');
  if (existsSync(releaseYmlPath)) {
    const releaseYml = readFileSync(releaseYmlPath, 'utf8');
    if (!releaseYml.includes("npm_config_package_lock: 'false'")) {
      issues.push({
        workspace: '<root>',
        field: '.github/workflows/release.yml',
        message: "缺少 npm_config_package_lock: 'false' 环境变量兜底",
      });
    }
    if (!releaseYml.includes("npm_config_workspaces_update: 'false'")) {
      issues.push({
        workspace: '<root>',
        field: '.github/workflows/release.yml',
        message: "缺少 npm_config_workspaces_update: 'false' 环境变量兜底",
      });
    }
    const activeYml = releaseYml
      .split(/\r?\n/)
      .filter((line) => !/^\s*#/.test(line))
      .join('\n');
    const msrIdx = activeYml.search(/\bmulti-semantic-release\b/);
    const buildIdx = activeYml.search(
      /\bbun\s+run\s+(?:ci\s+--\s+--only\s+build|build)\b/,
    );
    if (msrIdx !== -1 && (buildIdx === -1 || buildIdx > msrIdx)) {
      issues.push({
        workspace: '<root>',
        field: '.github/workflows/release.yml',
        message:
          'release job 在 multi-semantic-release 前缺少 bun run ci -- --only build 预构建 (冷启动 runner 缺私有共享库 dist/*.d.ts 会致发布期 tsc 失败)',
      });
    }
  }
  return issues;
}

function main(): void {
  const issues = [...checkLockfileConsistency(), ...checkReleaseNpmIsolation()];
  if (issues.length === 0) {
    process.stdout.write(
      '锁文件一致性闸门全绿 ✓ (bun.lock 与全部工作区 package.json 及 npm 发布隔离配置同步)\n',
    );
    return;
  }
  process.stderr.write(
    `检出 ${issues.length} 项锁文件或 npm 发布隔离配置违规:\n`,
  );
  for (const item of issues) {
    process.stderr.write(
      `  [${item.workspace}] ${item.field} — ${item.message}\n`,
    );
  }
  process.stderr.write(
    '处置: 锁文件漂移请执行 bun install 刷新 bun.lock; npm 配置缺失请补齐 .npmrc / release.yml 后重试。\n',
  );
  process.exitCode = 1;
}

if (import.meta.main) main();
