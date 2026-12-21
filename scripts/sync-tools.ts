/**
 * CLI 工具单一事实清单 (`tools.manifest.json`) 同步器与漂移守卫:
 * 1. 双向对账 `tools.manifest.json` 与工作区全部带 `bin` 的 CLI 包 (零漏登记、零幽灵条目);
 * 2. 确定性生成每包 `packages/<cli>/install.sh` 与 `packages/<cli>/install.ps1` (macOS 专属包 Windows 零网络秒拒);
 * 3. 确定性同步根 `install.sh` 与 `install.ps1` 中 `# BEGIN:GENERATED_TOOLS_*` 围栏段落。
 *
 * 用法:
 *   bun scripts/sync-tools.ts          # 同步写回所有派生安装脚本与根安装器段落
 *   bun scripts/sync-tools.ts --check  # 只读校验 (CI `lint:tools` 门禁)
 */
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join, resolve } from 'node:path';

import {
  buildRootPs1Blocks,
  buildRootShBlocks,
  renderToolInstallPs1,
  renderToolInstallSh,
} from './lib/tools-installer-render.ts';
import {
  type ToolsManifest,
  isNativeBinaryTool,
  loadToolsManifest,
} from './lib/tools-manifest.ts';
import {
  type WorkspacePackage,
  listWorkspacePackages,
} from './lib/workspace.ts';

export interface SyncToolsOptions {
  root?: string;
  checkOnly?: boolean;
}

export interface SyncToolsResult {
  checkedFiles: number;
  drifted: string[];
  updated: string[];
  errors: string[];
}

const DEFAULT_ROOT = resolve(import.meta.dir, '..');

function resolvePrimaryBin(
  pkg: WorkspacePackage,
): { name: string; rel: string } | null {
  const raw = pkg.manifest.bin;
  if (typeof raw === 'string' && raw.trim() !== '') {
    const short = pkg.name.includes('/') ? pkg.name.split('/')[1]! : pkg.name;
    return { name: short, rel: raw.replace(/^\.\//, '') };
  }
  if (raw !== null && typeof raw === 'object' && !Array.isArray(raw)) {
    const pairs = Object.entries(raw as Record<string, unknown>)
      .filter((p): p is [string, string] => typeof p[1] === 'string')
      .sort(([a], [b]) => a.localeCompare(b));
    if (pairs.length > 0) {
      return { name: pairs[0]![0], rel: pairs[0]![1].replace(/^\.\//, '') };
    }
  }
  return null;
}

/** 双向校验 tools.manifest.json 与工作区带 bin 包的一致性 */
export function auditManifestAgainstWorkspace(
  root: string,
  manifest: ToolsManifest,
): string[] {
  const errors: string[] = [];
  const pkgs = listWorkspacePackages(root);
  const cliPkgs = new Map<
    string,
    { pkg: WorkspacePackage; binName: string; binRel: string }
  >();
  for (const pkg of pkgs) {
    const bin = resolvePrimaryBin(pkg);
    if (bin !== null) {
      cliPkgs.set(pkg.dir, { pkg, binName: bin.name, binRel: bin.rel });
    }
  }

  const seenDirs = new Set<string>();
  for (const tool of manifest.tools) {
    seenDirs.add(tool.cliDir);
    if (isNativeBinaryTool(tool)) {
      const cargoPath = join(root, tool.cliDir, 'Cargo.toml');
      if (!existsSync(cargoPath)) {
        errors.push(
          `tools.manifest.json 原生工具 "${tool.id}" (${tool.cliDir}) 缺少 Cargo.toml`,
        );
        continue;
      }
      const cargoText = readFileSync(cargoPath, 'utf8');
      if (!new RegExp(`^name\\s*=\\s*"${tool.bin}"`, 'm').test(cargoText)) {
        errors.push(
          `tools.manifest.json 原生工具 "${tool.id}".bin="${tool.bin}" 未在 ${tool.cliDir}/Cargo.toml 中声明`,
        );
      }
      continue;
    }
    const actual = cliPkgs.get(tool.cliDir);
    if (actual === undefined) {
      errors.push(
        `tools.manifest.json 登记的 "${tool.id}" (${tool.cliDir}) 在工作区中无对应带 bin 的包`,
      );
      continue;
    }
    if (actual.pkg.name !== tool.package) {
      errors.push(
        `tools.manifest.json "${tool.id}".package="${tool.package}" 与 ${tool.cliDir}/package.json ("${actual.pkg.name}") 不符`,
      );
    }
    if (actual.binName !== tool.bin) {
      errors.push(
        `tools.manifest.json "${tool.id}".bin="${tool.bin}" 与 ${tool.cliDir}/package.json ("${actual.binName}") 不符`,
      );
    }
    if (actual.binRel !== `bin/${tool.entryFile}`) {
      errors.push(
        `tools.manifest.json "${tool.id}".entryFile="${tool.entryFile}" 与 bin 声明 ("${actual.binRel}") 不符`,
      );
    }
    if (tool.apiDir !== undefined) {
      const apiPkg = pkgs.find((p) => p.dir === tool.apiDir);
      if (apiPkg === undefined) {
        errors.push(
          `tools.manifest.json "${tool.id}".apiDir="${tool.apiDir}" 不存在`,
        );
      } else if (
        tool.apiPackage !== undefined &&
        apiPkg.name !== tool.apiPackage
      ) {
        errors.push(
          `tools.manifest.json "${tool.id}".apiPackage="${tool.apiPackage}" 与 ${tool.apiDir}/package.json ("${apiPkg.name}") 不符`,
        );
      }
    }
  }

  for (const [dir, info] of cliPkgs) {
    if (!seenDirs.has(dir)) {
      errors.push(
        `工作区 CLI 包 ${info.pkg.name} (${dir}) 未登记在 tools.manifest.json 中 (请登记后运行 bun run sync:tools)`,
      );
    }
  }

  return errors;
}

/** 替换带 `# BEGIN:GENERATED_TOOLS_<KEY>` .. `# END:GENERATED_TOOLS_<KEY>` 围栏的代码块 */
export function applyGeneratedBlocks(
  content: string,
  blocks: Readonly<Record<string, string>>,
  fileLabel: string,
): { text: string; errors: string[] } {
  const errors: string[] = [];
  let updated = content;
  for (const [key, body] of Object.entries(blocks)) {
    const beginRe = new RegExp(
      `^([ \\t]*# BEGIN:GENERATED_TOOLS_${key})\\n[\\s\\S]*?^([ \\t]*# END:GENERATED_TOOLS_${key})$`,
      'm',
    );
    if (!beginRe.test(updated)) {
      errors.push(
        `${fileLabel} 缺少生成围栏 # BEGIN:GENERATED_TOOLS_${key} .. # END:GENERATED_TOOLS_${key}`,
      );
      continue;
    }
    updated = updated.replace(
      beginRe,
      (_match, begin: string, end: string) => `${begin}\n${body}\n${end}`,
    );
  }
  return { text: updated, errors };
}

function syncTextFile(options: {
  absPath: string;
  displayPath: string;
  expected: string;
  executable?: boolean;
  preserveBom?: boolean;
  checkOnly: boolean;
  drifted: string[];
  updated: string[];
}): void {
  const {
    absPath,
    displayPath,
    expected,
    executable,
    preserveBom,
    checkOnly,
    drifted,
    updated,
  } = options;
  const rawExists = existsSync(absPath);
  const rawText = rawExists ? readFileSync(absPath, 'utf8') : null;
  const hasBom = rawText !== null && rawText.startsWith('\uFEFF');
  const existingNorm =
    rawText !== null
      ? rawText.replace(/^\uFEFF/, '').replaceAll('\r\n', '\n')
      : null;
  if (existingNorm === expected) return;
  if (checkOnly) {
    drifted.push(displayPath);
    return;
  }
  mkdirSync(dirname(absPath), { recursive: true });
  const prefix = preserveBom === true && hasBom ? '\uFEFF' : '';
  writeFileSync(absPath, `${prefix}${expected}`, 'utf8');
  if (executable === true && process.platform !== 'win32') {
    chmodSync(absPath, 0o755);
  }
  updated.push(displayPath);
}

/** 同步全仓工具派生安装器与根安装器段落 */
export function syncTools(options: SyncToolsOptions = {}): SyncToolsResult {
  const root = options.root ?? DEFAULT_ROOT;
  const checkOnly = options.checkOnly === true;
  const drifted: string[] = [];
  const updated: string[] = [];
  let checkedFiles = 0;

  const manifest = loadToolsManifest(root);
  const errors = auditManifestAgainstWorkspace(root, manifest);
  if (!checkOnly && errors.length > 0) {
    return { checkedFiles, updated, drifted, errors };
  }

  const bunTools = manifest.tools.filter((t) => !isNativeBinaryTool(t));
  const bunManifest: ToolsManifest = { ...manifest, tools: bunTools };

  for (const tool of bunTools) {
    checkedFiles += 2;
    syncTextFile({
      absPath: join(root, tool.cliDir, 'install.sh'),
      displayPath: `${tool.cliDir}/install.sh`,
      expected: renderToolInstallSh(bunManifest, tool),
      executable: true,
      checkOnly,
      drifted,
      updated,
    });
    syncTextFile({
      absPath: join(root, tool.cliDir, 'install.ps1'),
      displayPath: `${tool.cliDir}/install.ps1`,
      expected: renderToolInstallPs1(bunManifest, tool),
      preserveBom: true,
      checkOnly,
      drifted,
      updated,
    });
  }

  const rootShPath = join(root, 'install.sh');
  if (existsSync(rootShPath)) {
    checkedFiles += 1;
    const raw = readFileSync(rootShPath, 'utf8').replaceAll('\r\n', '\n');
    const applied = applyGeneratedBlocks(
      raw,
      buildRootShBlocks(bunManifest),
      'install.sh',
    );
    errors.push(...applied.errors);
    if (applied.errors.length === 0) {
      syncTextFile({
        absPath: rootShPath,
        displayPath: 'install.sh',
        expected: applied.text,
        executable: true,
        checkOnly,
        drifted,
        updated,
      });
    }
  }

  const rootPs1Path = join(root, 'install.ps1');
  if (existsSync(rootPs1Path)) {
    checkedFiles += 1;
    const raw = readFileSync(rootPs1Path, 'utf8')
      .replace(/^\uFEFF/, '')
      .replaceAll('\r\n', '\n');
    const applied = applyGeneratedBlocks(
      raw,
      buildRootPs1Blocks(bunManifest),
      'install.ps1',
    );
    errors.push(...applied.errors);
    if (applied.errors.length === 0) {
      syncTextFile({
        absPath: rootPs1Path,
        displayPath: 'install.ps1',
        expected: applied.text,
        preserveBom: true,
        checkOnly,
        drifted,
        updated,
      });
    }
  }

  return { checkedFiles, drifted, updated, errors };
}

function main(): void {
  const checkOnly = process.argv.includes('--check');
  const res = syncTools({ checkOnly });
  if (res.errors.length > 0) {
    process.stderr.write(
      `tools.manifest.json 对账失败 (${res.errors.length} 项):\n`,
    );
    for (const err of res.errors) process.stderr.write(`  - ${err}\n`);
    process.exitCode = 1;
    return;
  }
  if (checkOnly) {
    if (res.drifted.length === 0) {
      process.stdout.write(
        `工具清单与安装器单源校验全绿 ✓ (共校验 ${res.checkedFiles} 份文件)\n`,
      );
      return;
    }
    process.stderr.write(
      `发现 ${res.drifted.length} 份文件偏离 tools.manifest.json (请运行 bun run sync:tools 同步):\n`,
    );
    for (const item of res.drifted) process.stderr.write(`  - ${item}\n`);
    process.exitCode = 1;
    return;
  }
  if (res.updated.length === 0) {
    process.stdout.write(
      `全部工具安装器已与 tools.manifest.json 对齐 ✓ (${res.checkedFiles} 份文件)\n`,
    );
    return;
  }
  process.stdout.write(
    `已按 tools.manifest.json 同步 ${res.updated.length}/${res.checkedFiles} 份文件:\n`,
  );
  for (const item of res.updated) process.stdout.write(`  ✓ ${item}\n`);
}

if (import.meta.main) main();
