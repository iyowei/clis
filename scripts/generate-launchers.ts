/**
 * CLI 启动器单源生成器与漂移守卫:
 * 从 `scripts/lib/launcher-template.ts` 为工作区全部 CLI 包生成/校验
 * `bin/<name>`、`bin/<name>.cmd`、`bin/<name>.mjs`、`bin/<name>.d.mts` 与 `bin/bunfig.toml`。
 *
 * 用法:
 *   bun scripts/generate-launchers.ts          # 按单源模板同步写回全部 CLI 启动器
 *   bun scripts/generate-launchers.ts --check  # 只读校验是否与单源模板逐字节一致
 */
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join } from 'node:path';

import {
  deriveLauncherSpec,
  expectedLauncherFiles,
} from './lib/launcher-template.ts';
import { listWorkspacePackages } from './lib/workspace.ts';
import { REPO_ROOT } from './lint-doc-shared.ts';

export interface SyncLaunchersOptions {
  root?: string;
  checkOnly?: boolean;
}

export interface SyncLaunchersResult {
  checkedFiles: number;
  drifted: string[];
  updated: string[];
}

function listCliBinPairs(root: string): Array<{
  pkg: ReturnType<typeof listWorkspacePackages>[number];
  binName: string;
}> {
  const out: Array<{
    pkg: ReturnType<typeof listWorkspacePackages>[number];
    binName: string;
  }> = [];
  for (const pkg of listWorkspacePackages(root)) {
    const rawBin = pkg.manifest.bin;
    if (typeof rawBin === 'string') {
      const short = pkg.name.includes('/') ? pkg.name.split('/')[1]! : pkg.name;
      out.push({ pkg, binName: short });
      continue;
    }
    if (
      rawBin !== null &&
      typeof rawBin === 'object' &&
      !Array.isArray(rawBin)
    ) {
      for (const binName of Object.keys(rawBin).sort()) {
        out.push({ pkg, binName });
      }
    }
  }
  return out;
}

export function syncAllLaunchers(
  options: SyncLaunchersOptions = {},
): SyncLaunchersResult {
  const root = options.root ?? REPO_ROOT;
  const checkOnly = options.checkOnly === true;
  const drifted: string[] = [];
  const updated: string[] = [];
  let checkedFiles = 0;

  for (const { pkg, binName } of listCliBinPairs(root)) {
    const spec = deriveLauncherSpec(pkg, binName);
    for (const file of expectedLauncherFiles(spec)) {
      checkedFiles += 1;
      const abs = join(root, pkg.dir, file.relPath);
      const display = `${pkg.dir}/${file.relPath}`;
      const existing = existsSync(abs)
        ? readFileSync(abs, 'utf8').replaceAll('\r\n', '\n')
        : null;
      if (existing === file.content) continue;
      if (checkOnly) {
        drifted.push(display);
        continue;
      }
      mkdirSync(dirname(abs), { recursive: true });
      writeFileSync(abs, file.content, 'utf8');
      if (file.executable && process.platform !== 'win32') {
        chmodSync(abs, 0o755);
      }
      updated.push(display);
    }
  }

  return { checkedFiles, drifted, updated };
}

function main(): void {
  const checkOnly = process.argv.includes('--check');
  const res = syncAllLaunchers({ checkOnly });
  if (checkOnly) {
    if (res.drifted.length === 0) {
      process.stdout.write(
        `启动器单源校验全绿 ✓ (共校验 ${res.checkedFiles} 份文件)\n`,
      );
      return;
    }
    process.stderr.write(
      `发现 ${res.drifted.length} 份启动器偏离单源模板 (禁止手工修改, 请运行 bun scripts/generate-launchers.ts 同步):\n`,
    );
    for (const item of res.drifted) {
      process.stderr.write(`  - ${item}\n`);
    }
    process.exitCode = 1;
    return;
  }
  if (res.updated.length === 0) {
    process.stdout.write(
      `全部启动器已与单源模板对齐 ✓ (${res.checkedFiles} 份文件)\n`,
    );
    return;
  }
  process.stdout.write(
    `已从单源模板同步 ${res.updated.length}/${res.checkedFiles} 份启动器文件:\n`,
  );
  for (const item of res.updated) {
    process.stdout.write(`  ✓ ${item}\n`);
  }
}

if (import.meta.main) main();
