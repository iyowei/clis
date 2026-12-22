/**
 * 零摩擦新增 CLI 工具脚手架 (`bun run new:tool <name>`):
 * 支持 `--lang ts|rust` (别名 `--template ts|rust`, 交互终端省略时自动协商询问),
 * 一条命令自动完成全部跨仓登记动作:
 * - TypeScript (`--lang ts`, 默认):
 *   1. 生成标准双包 (`packages/<name>` + `packages/<name>-cli`) 或 `--single` 单包目录、源码与双语 README;
 *   2. 更新根 `tsconfig.json` 的 `paths`;
 *   3. 写入 `tools.manifest.json`, 自动同步 `bin/*` 启动器、`install.{sh,ps1}`、根安装器与根索引。
 * - Pure Rust (`--lang rust`):
 *   1. 生成单二进制纯 Rust crate (`packages/<name>`), 内置 `#![forbid(unsafe_code)]`、`fan-cli` 级视觉体系、
 *      80 列双语帮助、人类可读 `doctor`、有界缓存 TTL 治理 (`cache`)、Rayon `-j/--jobs`、`SIGINT -> 130`、
 *      ADR 0042 §4.5.3 安全 I/O 与 `verify-release.sh`;
 *   2. 自动登记进根 `Cargo.toml` `[workspace] members`;
 *   3. 写入 `tools.manifest.json` (`runtime: "native-binary"`), 同步原生 `install.{sh,ps1}` 与仓根索引。
 *
 * 用法:
 *   bun scripts/new-tool.ts <name> [--lang ts|rust] [--single] [--macos-only] [--scope @iyowei]
 *     [--desc-zh "..."] [--desc-en "..."] [--menu-desc-zh "..."] [--menu-desc-en "..."]
 *     [--homebrew-desc "..."] [--dry-run]
 */
import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
} from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline/promises';

import { syncAllLaunchers } from './generate-launchers.ts';
import {
  assertNoManifestCollisions,
  buildToolManifestEntry,
  formatCompactToolsManifest,
  insertCargoWorkspaceMember,
  insertTsconfigPath,
  syncRootDocIndexes,
} from './lib/new-tool-root-sync.ts';
import { buildRustCliFiles } from './lib/new-tool-rust-template.ts';
import type { NewToolSpec, ToolLang } from './lib/new-tool-templates.ts';
import { buildTsApiFiles, buildTsCliFiles } from './lib/new-tool-ts-files.ts';
import {
  TOOLS_MANIFEST_FILENAME,
  loadToolsManifest,
} from './lib/tools-manifest.ts';
import { syncTools } from './sync-tools.ts';

export interface NewToolOptions {
  name: string;
  lang?: ToolLang;
  root?: string;
  scope?: string;
  single?: boolean;
  macosOnly?: boolean;
  descZh?: string;
  descEn?: string;
  menuDescZh?: string;
  menuDescEn?: string;
  homebrewDesc?: string;
  dryRun?: boolean;
}

export interface NewToolResult {
  spec: NewToolSpec;
  createdFiles: string[];
  updatedFiles: string[];
}

const DEFAULT_ROOT = resolve(import.meta.dir, '..');

/** 校验并归一化 `--lang` 参数 (`ts` | `rust`, 交互选项支持 `1`/`2`) */
export function parseToolLang(raw: string): ToolLang {
  const norm = raw.trim().toLowerCase();
  if (
    norm === 'ts' ||
    norm === 'typescript' ||
    norm === 'bun' ||
    norm === '1'
  ) {
    return 'ts';
  }
  if (norm === 'rust' || norm === 'rs' || norm === '2') {
    return 'rust';
  }
  throw new Error(`非法 --lang "${raw}": 仅支持 ts 或 rust`);
}

/** 校验工具名 (kebab-case) 并派生环境变量前缀 */
export function buildNewToolSpec(
  options: NewToolOptions,
  repo: string,
): NewToolSpec {
  const id = options.name.trim().toLowerCase();
  if (
    !/^[a-z][a-z0-9-]{1,31}$/.test(id) ||
    id.includes('--') ||
    id.endsWith('-')
  ) {
    throw new Error(
      `非法工具名 "${options.name}": 须为 2-32 位小写字母/数字/连字符 (如 my-tool)`,
    );
  }
  const lang: ToolLang = options.lang ?? 'ts';
  const scope = (options.scope ?? '@iyowei').trim();
  if (!/^@[a-z0-9][a-z0-9._-]*$/.test(scope)) {
    throw new Error(
      `非法 --scope "${options.scope ?? ''}": 须为小写 npm scope (如 @iyowei)`,
    );
  }
  const rawDescZh = options.descZh?.trim() || `${id} 命令行工具`;
  const rawDescEn = options.descEn?.trim() || `${id} command-line tool`;
  const menuDescZh = options.menuDescZh?.trim() || undefined;
  const menuDescEn = options.menuDescEn?.trim() || undefined;
  const homebrewDesc = options.homebrewDesc?.trim() || undefined;
  const textFields = [
    rawDescZh,
    rawDescEn,
    menuDescZh ?? '',
    menuDescEn ?? '',
    homebrewDesc ?? '',
  ];
  if (textFields.some((v) => /[\0\r\n]/.test(v))) {
    throw new Error('工具描述参数禁止包含换行符或 NUL');
  }
  if (homebrewDesc !== undefined && homebrewDesc.length > 80) {
    throw new Error(
      `--homebrew-desc 超过 Homebrew 80 字符上限 (当前 ${String(homebrewDesc.length)} 字符)`,
    );
  }
  const single = lang === 'rust' ? true : options.single === true;
  const envPrefix = id.toUpperCase().replaceAll('-', '_');
  const cliDir = single ? `packages/${id}` : `packages/${id}-cli`;
  const apiDir = single ? undefined : `packages/${id}`;
  const cliPackage = single ? id : `${scope}/${id}-cli`;
  const apiPackage = single ? undefined : `${scope}/${id}`;

  return {
    id,
    bin: id,
    lang,
    scope,
    single,
    macosOnly: options.macosOnly === true,
    descZh: rawDescZh,
    descEn: rawDescEn,
    ...(menuDescZh !== undefined ? { menuDescZh } : {}),
    ...(menuDescEn !== undefined ? { menuDescEn } : {}),
    ...(homebrewDesc !== undefined ? { homebrewDesc } : {}),
    envPrefix,
    repo,
    ...(apiDir !== undefined ? { apiDir } : {}),
    cliDir,
    ...(apiPackage !== undefined ? { apiPackage } : {}),
    cliPackage,
  };
}

function readPkgVersion(
  root: string,
  relDir: string,
  fallback: string,
): string {
  const p = join(root, relDir, 'package.json');
  if (!existsSync(p)) return fallback;
  const parsed = JSON.parse(readFileSync(p, 'utf8')) as { version?: unknown };
  return typeof parsed.version === 'string' ? parsed.version : fallback;
}

function writeBatch(
  root: string,
  entries: ReadonlyArray<readonly [string, string]>,
  dryRun: boolean,
  created: string[],
): void {
  for (const [relPath, content] of entries) {
    created.push(relPath);
    if (dryRun) continue;
    const abs = join(root, relPath);
    mkdirSync(dirname(abs), { recursive: true });
    writeFileSync(abs, content, 'utf8');
    if (relPath.endsWith('.sh') && process.platform !== 'win32') {
      chmodSync(abs, 0o755);
    }
  }
}

/** 创建新工具并自动同步全仓清单、tsconfig/Cargo.toml、启动器、README/CONTRIBUTING/docs 索引与安装器 */
export function scaffoldNewTool(options: NewToolOptions): NewToolResult {
  const root = options.root ?? DEFAULT_ROOT;
  const dryRun = options.dryRun === true;
  const manifest = loadToolsManifest(root);
  const spec = buildNewToolSpec(options, manifest.repo);

  assertNoManifestCollisions(manifest.tools, spec);
  if (existsSync(join(root, spec.cliDir))) {
    throw new Error(`目标目录已存在: ${spec.cliDir}`);
  }
  if (spec.apiDir !== undefined && existsSync(join(root, spec.apiDir))) {
    throw new Error(`目标目录已存在: ${spec.apiDir}`);
  }

  const createdFiles: string[] = [];
  const updatedFiles: string[] = [];
  const licensePath = join(root, 'LICENSE');
  const licenseText = existsSync(licensePath)
    ? readFileSync(licensePath, 'utf8')
    : 'MIT License\n';
  const sharedVersions = {
    i18n: readPkgVersion(root, 'packages/cli-i18n', '1.0.0'),
    updater: readPkgVersion(root, 'packages/cli-updater', '1.0.0'),
  };

  if (spec.lang === 'rust') {
    writeBatch(
      root,
      buildRustCliFiles(spec, licenseText),
      dryRun,
      createdFiles,
    );
  } else {
    writeBatch(root, buildTsApiFiles(spec, licenseText), dryRun, createdFiles);
    writeBatch(
      root,
      buildTsCliFiles(spec, sharedVersions, licenseText),
      dryRun,
      createdFiles,
    );
  }

  const newEntry = buildToolManifestEntry(spec);

  if (dryRun) {
    if (spec.lang === 'rust') {
      if (existsSync(join(root, 'Cargo.toml'))) {
        updatedFiles.push('Cargo.toml');
      }
      updatedFiles.push(
        TOOLS_MANIFEST_FILENAME,
        `${spec.cliDir}/install.sh`,
        `${spec.cliDir}/install.ps1`,
        'install.sh',
        'install.ps1',
        ...syncRootDocIndexes(root, spec, true),
      );
      return { spec, createdFiles, updatedFiles };
    }
    if (
      spec.apiPackage !== undefined &&
      existsSync(join(root, 'tsconfig.json'))
    ) {
      updatedFiles.push('tsconfig.json');
    }
    updatedFiles.push(
      TOOLS_MANIFEST_FILENAME,
      `${spec.cliDir}/bin/${spec.bin}`,
      `${spec.cliDir}/bin/${spec.bin}.cmd`,
      `${spec.cliDir}/bin/${spec.bin}.mjs`,
      `${spec.cliDir}/bin/${spec.bin}.d.mts`,
      `${spec.cliDir}/bin/bunfig.toml`,
      `${spec.cliDir}/install.sh`,
      `${spec.cliDir}/install.ps1`,
      'install.sh',
      'install.ps1',
      ...syncRootDocIndexes(root, spec, true),
    );
    return { spec, createdFiles, updatedFiles };
  }

  if (spec.lang === 'rust') {
    const cargoPath = join(root, 'Cargo.toml');
    if (existsSync(cargoPath)) {
      const before = readFileSync(cargoPath, 'utf8');
      const after = insertCargoWorkspaceMember(before, spec.cliDir);
      if (after !== before) {
        writeFileSync(cargoPath, after, 'utf8');
        updatedFiles.push('Cargo.toml');
      }
    }
  } else if (spec.apiPackage !== undefined && spec.apiDir !== undefined) {
    const tsPath = join(root, 'tsconfig.json');
    if (existsSync(tsPath)) {
      const before = readFileSync(tsPath, 'utf8');
      const after = insertTsconfigPath(
        before,
        spec.apiPackage,
        `./${spec.apiDir}/src/index.ts`,
      );
      if (after !== before) {
        writeFileSync(tsPath, after, 'utf8');
        updatedFiles.push('tsconfig.json');
      }
    }
  }

  writeFileSync(
    join(root, TOOLS_MANIFEST_FILENAME),
    formatCompactToolsManifest({
      ...manifest,
      tools: [...manifest.tools, newEntry],
    }),
    'utf8',
  );
  updatedFiles.push(TOOLS_MANIFEST_FILENAME);

  if (spec.lang === 'ts') {
    updatedFiles.push(...syncAllLaunchers({ root }).updated);
  }
  const toolRes = syncTools({ root });
  if (toolRes.errors.length > 0) {
    throw new Error(`同步工具清单失败: ${toolRes.errors.join('; ')}`);
  }
  updatedFiles.push(...toolRes.updated);
  updatedFiles.push(...syncRootDocIndexes(root, spec, false));

  const fmtTargets = [...new Set([...createdFiles, ...updatedFiles])].filter(
    (f) => /\.(?:[cm]?ts|[cm]?js|json|md)$/.test(f),
  );
  if (
    fmtTargets.length > 0 &&
    basename(process.execPath).toLowerCase().startsWith('bun')
  ) {
    const fmtRes = spawnSync(process.execPath, ['fmt', ...fmtTargets], {
      cwd: root,
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 30_000,
    });
    if (fmtRes.status !== 0) {
      const detail =
        (fmtRes.stderr?.toString('utf8') ?? '').trim() ||
        fmtRes.error?.message ||
        `exit ${String(fmtRes.status)}`;
      throw new Error(`bun fmt 格式化新工具模板失败: ${detail}`);
    }
  }

  return { spec, createdFiles, updatedFiles };
}

function parseCliArgs(argv: readonly string[]): NewToolOptions {
  let name = '';
  let lang: ToolLang | undefined;
  let single = false;
  let macosOnly = false;
  let dryRun = false;
  let descZh: string | undefined;
  let descEn: string | undefined;
  let menuDescZh: string | undefined;
  let menuDescEn: string | undefined;
  let homebrewDesc: string | undefined;
  let scope: string | undefined;

  for (let i = 0; i < argv.length; i += 1) {
    const a = argv[i]!;
    if (a === '-h' || a === '--help') {
      process.stdout.write(
        '用法: bun run new:tool <name> [--lang ts|rust] [--single] [--macos-only] [--scope @iyowei]\n' +
          '  [--desc-zh "..."] [--desc-en "..."] [--menu-desc-zh "..."] [--menu-desc-en "..."]\n' +
          '  [--homebrew-desc "..."] [--dry-run]\n' +
          '说明:\n' +
          '  --lang / --template   选择模板语言 (ts | rust); 交互终端省略时自动询问协商, 脚本环境默认 ts\n',
      );
      process.exit(0);
    }
    if ((a === '--lang' || a === '--template') && argv[i + 1] !== undefined) {
      lang = parseToolLang(argv[i + 1]!);
      i += 1;
    } else if (a.startsWith('--lang=')) {
      lang = parseToolLang(a.slice('--lang='.length));
    } else if (a.startsWith('--template=')) {
      lang = parseToolLang(a.slice('--template='.length));
    } else if (a === '--single') {
      single = true;
    } else if (a === '--macos-only') {
      macosOnly = true;
    } else if (a === '--dry-run') {
      dryRun = true;
    } else if (a === '--desc-zh' && argv[i + 1] !== undefined) {
      descZh = argv[i + 1];
      i += 1;
    } else if (a === '--desc-en' && argv[i + 1] !== undefined) {
      descEn = argv[i + 1];
      i += 1;
    } else if (a === '--menu-desc-zh' && argv[i + 1] !== undefined) {
      menuDescZh = argv[i + 1];
      i += 1;
    } else if (a === '--menu-desc-en' && argv[i + 1] !== undefined) {
      menuDescEn = argv[i + 1];
      i += 1;
    } else if (a === '--homebrew-desc' && argv[i + 1] !== undefined) {
      homebrewDesc = argv[i + 1];
      i += 1;
    } else if (a === '--scope' && argv[i + 1] !== undefined) {
      scope = argv[i + 1];
      i += 1;
    } else if (!a.startsWith('-') && name === '') {
      name = a;
    } else {
      throw new Error(`未知或缺少值的参数: ${a}`);
    }
  }
  if (name === '') {
    throw new Error(
      '请指定新工具名称, 例如: bun run new:tool my-tool [--lang ts|rust]',
    );
  }
  return {
    name,
    ...(lang !== undefined ? { lang } : {}),
    single,
    macosOnly,
    dryRun,
    descZh,
    descEn,
    menuDescZh,
    menuDescEn,
    homebrewDesc,
    scope,
  };
}

async function negotiateLangInteractive(): Promise<ToolLang> {
  const rl = createInterface({ input: process.stdin, output: process.stdout });
  try {
    for (let attempt = 0; attempt < 3; attempt += 1) {
      const answer = (
        await rl.question('请选择工具实现语言 [1: ts (默认) / 2: rust]: ')
      ).trim();
      if (answer === '') return 'ts';
      try {
        return parseToolLang(answer);
      } catch (err) {
        if (attempt === 2) throw err;
        process.stderr.write(
          `无效输入 "${answer}", 请输入 ts / rust (或 1 / 2)。\n`,
        );
      }
    }
    return 'ts';
  } finally {
    rl.close();
  }
}

async function main(): Promise<void> {
  const opts = parseCliArgs(process.argv.slice(2));
  if (
    opts.lang === undefined &&
    opts.dryRun !== true &&
    process.stdin.isTTY &&
    process.stdout.isTTY
  ) {
    opts.lang = await negotiateLangInteractive();
  }
  const res = scaffoldNewTool(opts);
  const tag = opts.dryRun === true ? '[dry-run] 计划' : '已完成';
  process.stdout.write(
    `${tag}新增 ${res.spec.lang.toUpperCase()} 工具 ${res.spec.id} (${res.spec.cliPackage}): 创建 ${String(res.createdFiles.length)} 份文件, 同步 ${String(res.updatedFiles.length)} 份配置/安装器/索引。\n`,
  );
  if (opts.dryRun === true) {
    process.stdout.write(
      `计划新建:\n${res.createdFiles.map((f) => `  + ${f}`).join('\n')}\n`,
    );
    process.stdout.write(
      `计划同步:\n${res.updatedFiles.map((f) => `  ~ ${f}`).join('\n')}\n`,
    );
    return;
  }
  if (res.spec.lang === 'rust') {
    process.stdout.write(
      `下一步:\n  1. cargo test -p ${res.spec.id} && cargo clippy -p ${res.spec.id} --all-targets -- -D warnings\n  2. cargo build --release -p ${res.spec.id} && bash ${res.spec.cliDir}/scripts/verify-release.sh\n  3. bun run ci (含 lint:rust、lint:cli、lint:docs 与 lint:tools)\n  4. 首发参见 docs/designs/rust-workspace-governance.md\n`,
    );
    return;
  }
  process.stdout.write(
    '下一步:\n  1. bun install && bun run ci\n  2. 实现领域逻辑后按需建立 docs/ 并更新 README 示例\n  3. 公开发布 npm / Homebrew 参见 docs/releasing.md\n',
  );
}

if (import.meta.main) {
  await main();
}
