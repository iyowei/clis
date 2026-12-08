/**
 * 模板资产构建脚本: 将 packages/redd/template/ 下的模板复制到发布资产目录 assets/template/,
 * 并将以点号开头的隐藏文件 (.env.tmpl / .helmignore) 转为无点载体名,
 * 避免包管理器打包或安装时剔除隐藏文件, 同时写出 assets/manifest.json。
 */
import {
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

import { ASSET_CARRIERS } from '../src/assets.ts';

export const PACKAGE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '..',
);

export { ASSET_CARRIERS };

export const toPosixPath = (p: string): string =>
  p.split(sep).join('/').replaceAll('\\', '/');

const toCarrierName = (fileName: string): string =>
  ASSET_CARRIERS[fileName] ?? fileName;

const collectTemplateFiles = (
  dir: string,
  baseDir: string,
  out: string[] = [],
): string[] => {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (
      entry.name === '.DS_Store' ||
      entry.name.endsWith('.modified') ||
      entry.name.endsWith('.deleted')
    ) {
      continue;
    }
    const abs = join(dir, entry.name);
    if (entry.isSymbolicLink()) {
      throw new Error(
        `模板源目录禁止包含符号链接: ${toPosixPath(relative(baseDir, abs))}`,
      );
    }
    if (entry.isDirectory()) {
      collectTemplateFiles(abs, baseDir, out);
    } else if (entry.isFile()) {
      out.push(toPosixPath(relative(baseDir, abs)));
    }
  }
  return out.sort();
};

export const buildReddAssets = (pkgRoot: string = PACKAGE_ROOT): string[] => {
  const srcRoot = join(pkgRoot, 'template');
  if (!existsSync(srcRoot)) {
    throw new Error(`模板源目录不存在: ${srcRoot}`);
  }
  if (lstatSync(srcRoot).isSymbolicLink()) {
    throw new Error(`模板源目录禁止为符号链接: ${srcRoot}`);
  }
  const assetsRoot = join(pkgRoot, 'assets');
  const dstRoot = join(assetsRoot, 'template');
  rmSync(assetsRoot, { recursive: true, force: true });
  mkdirSync(dstRoot, { recursive: true });

  const relFiles = collectTemplateFiles(srcRoot, srcRoot);
  const emitted: string[] = [];

  for (const rel of relFiles) {
    const normalized = toPosixPath(rel);
    const parts = normalized.split('/');
    const lastIdx = parts.length - 1;
    parts[lastIdx] = toCarrierName(parts[lastIdx]!);
    const carrierRel = parts.join('/');
    if (parts.some((seg) => seg.startsWith('.'))) {
      throw new Error(`模板资产存在未登记的隐藏点文件或目录: ${normalized}`);
    }
    const dstPath = join(dstRoot, ...parts);
    mkdirSync(dirname(dstPath), { recursive: true });
    copyFileSync(join(srcRoot, ...normalized.split('/')), dstPath);
    emitted.push(carrierRel);
  }

  emitted.sort();
  writeFileSync(
    join(assetsRoot, 'manifest.json'),
    `${JSON.stringify({ schemaVersion: 1, files: emitted }, null, 2)}\n`,
    'utf8',
  );
  return emitted;
};

export type BuildAssetsCliAction =
  | { action: 'build' }
  | { action: 'help' }
  | { action: 'error'; message: string };

export const parseBuildAssetsArgs = (
  argv: readonly string[],
): BuildAssetsCliAction => {
  if (argv.length === 0) return { action: 'build' };
  if (argv.length === 1 && (argv[0] === '--help' || argv[0] === '-h')) {
    return { action: 'help' };
  }
  return {
    action: 'error',
    message: `未知参数: ${argv.join(' ')} (用法: bun scripts/build-assets.ts [--help])`,
  };
};

if (import.meta.main) {
  const parsed = parseBuildAssetsArgs(process.argv.slice(2));
  if (parsed.action === 'help') {
    process.stdout.write(
      '用法: bun scripts/build-assets.ts [--help]\n将 template/ 构建到 assets/template/ 并写出 assets/manifest.json。\n',
    );
  } else if (parsed.action === 'error') {
    process.stderr.write(`${parsed.message}\n`);
    process.exitCode = 2;
  } else {
    const emitted = buildReddAssets();
    process.stdout.write(
      `redd 模板资产已构建至 assets/template/ (${emitted.length} 个文件)\n`,
    );
  }
}
