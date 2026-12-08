/**
 * CLI 包资产同步脚本: 从兄弟包 ../redd/assets 同步模板资产与 manifest.json 至 packages/redd-cli/assets/,
 * 使 @iyowei/redd-cli 在独立发布与离线安装时 100% 自包含、零外部运行时依赖。
 */
import { spawnSync } from 'node:child_process';
import {
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  rmSync,
} from 'node:fs';
import { dirname, isAbsolute, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildReddAssets } from '../../redd/scripts/build-assets.ts';

export const PACKAGE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '..',
);

const BUILD_SCRIPT_TIMEOUT_MS = 60_000;
const WIN32_DRIVE_PREFIX_RE = /^[A-Za-z]:/;

const assertSafeRelativeAsset = (rel: string): string[] => {
  if (
    rel === '' ||
    isAbsolute(rel) ||
    rel.includes('\\') ||
    rel.includes('\0') ||
    WIN32_DRIVE_PREFIX_RE.test(rel)
  ) {
    throw new Error(`源资产清单包含非法相对路径: ${rel}`);
  }
  const parts = rel.split('/');
  if (parts.some((seg) => seg === '' || seg === '.' || seg === '..')) {
    throw new Error(`源资产清单包含越界或空路径段: ${rel}`);
  }
  return parts;
};

const readLstatIfExists = (targetPath: string) => {
  try {
    return lstatSync(targetPath);
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    if (code === 'ENOENT') return null;
    throw err;
  }
};

const assertRegularNonSymlinkFile = (filePath: string, label: string): void => {
  const st = readLstatIfExists(filePath);
  if (st === null) {
    throw new Error(`${label}缺失: ${filePath}`);
  }
  if (st.isSymbolicLink()) {
    throw new Error(`${label}禁止为符号链接: ${filePath}`);
  }
  if (!st.isFile()) {
    throw new Error(`${label}不是普通文件: ${filePath}`);
  }
};

const assertRealDirectory = (dirPath: string, label: string): void => {
  const st = readLstatIfExists(dirPath);
  if (st === null) {
    throw new Error(`${label}缺失: ${dirPath}`);
  }
  if (st.isSymbolicLink()) {
    throw new Error(`${label}禁止为符号链接: ${dirPath}`);
  }
  if (!st.isDirectory()) {
    throw new Error(`${label}不是目录: ${dirPath}`);
  }
};

const readSourceManifest = (srcManifest: string): string[] => {
  assertRegularNonSymlinkFile(srcManifest, '源资产清单');
  let raw: unknown;
  try {
    raw = JSON.parse(readFileSync(srcManifest, 'utf8'));
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    throw new Error(`源资产清单不是合法 JSON (${srcManifest}): ${msg}`);
  }
  if (raw === null || typeof raw !== 'object' || Array.isArray(raw)) {
    throw new Error(`源资产清单形状不合法: ${srcManifest}`);
  }
  const parsed = raw as { schemaVersion?: unknown; files?: unknown };
  if (
    parsed.schemaVersion !== 1 ||
    !Array.isArray(parsed.files) ||
    parsed.files.some((f) => typeof f !== 'string' || f === '')
  ) {
    throw new Error(`源资产清单形状不合法: ${srcManifest}`);
  }
  return parsed.files as string[];
};

const validateSourceAssetPlan = (
  srcAssets: string,
  files: readonly string[],
): Array<{ parts: string[]; srcFile: string }> => {
  assertRealDirectory(srcAssets, '源资产目录');
  const srcTemplateRoot = join(srcAssets, 'template');
  assertRealDirectory(srcTemplateRoot, '源模板目录');

  const seen = new Set<string>();
  const plan: Array<{ parts: string[]; srcFile: string }> = [];
  for (const rel of files) {
    const parts = assertSafeRelativeAsset(rel);
    if (seen.has(rel)) {
      throw new Error(`源资产清单包含重复路径: ${rel}`);
    }
    seen.add(rel);

    let cursor = srcTemplateRoot;
    for (const seg of parts.slice(0, -1)) {
      cursor = join(cursor, seg);
      assertRealDirectory(cursor, '源资产子目录');
    }
    const srcFile = join(srcTemplateRoot, ...parts);
    assertRegularNonSymlinkFile(srcFile, '源资产清单声明的文件');
    plan.push({ parts, srcFile });
  }
  return plan;
};

const refreshSourceAssets = (apiPkgRoot: string, srcManifest: string): void => {
  const buildScript = join(apiPkgRoot, 'scripts/build-assets.ts');
  if (existsSync(buildScript)) {
    if (resolve(apiPkgRoot) === resolve(PACKAGE_ROOT, '../redd')) {
      buildReddAssets(apiPkgRoot);
      return;
    }
    const res = spawnSync(process.execPath, [buildScript], {
      cwd: apiPkgRoot,
      stdio: ['ignore', 'inherit', 'inherit'],
      timeout: BUILD_SCRIPT_TIMEOUT_MS,
    });
    if (res.error) {
      throw new Error(
        `自动构建 @iyowei/redd 模板资产失败: ${res.error.message}`,
      );
    }
    if (res.status !== 0) {
      const detail = res.signal
        ? `信号 ${res.signal}`
        : `退出码 ${res.status ?? 1}`;
      throw new Error(`自动构建 @iyowei/redd 模板资产失败 (${detail})`);
    }
    return;
  }

  if (!existsSync(srcManifest)) {
    throw new Error(
      `找不到 @iyowei/redd 模板资产 (${srcManifest}), 请先构建 @iyowei/redd`,
    );
  }
};

export const syncReddCliAssets = (
  cliPkgRoot: string = PACKAGE_ROOT,
  apiPkgRoot: string = resolve(cliPkgRoot, '../redd'),
): string[] => {
  const srcAssets = join(apiPkgRoot, 'assets');
  const srcManifest = join(srcAssets, 'manifest.json');

  refreshSourceAssets(apiPkgRoot, srcManifest);

  const files = readSourceManifest(srcManifest);
  const plan = validateSourceAssetPlan(srcAssets, files);

  const dstAssets = join(cliPkgRoot, 'assets');
  const dstStat = readLstatIfExists(dstAssets);
  if (dstStat !== null && dstStat.isSymbolicLink()) {
    throw new Error(`目标资产目录禁止为符号链接: ${dstAssets}`);
  }

  const dstTemplateRoot = join(dstAssets, 'template');
  rmSync(dstAssets, { recursive: true, force: true });
  mkdirSync(dstTemplateRoot, { recursive: true });
  copyFileSync(srcManifest, join(dstAssets, 'manifest.json'));

  for (const { parts, srcFile } of plan) {
    const dstFile = join(dstTemplateRoot, ...parts);
    mkdirSync(dirname(dstFile), { recursive: true });
    copyFileSync(srcFile, dstFile);
  }

  return files;
};

if (import.meta.main) {
  const files = syncReddCliAssets();
  process.stdout.write(
    `redd-cli 已同步 ${files.length} 个模板资产至 assets/template/\n`,
  );
}
