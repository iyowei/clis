/**
 * 零摩擦新增 CLI 工具脚手架 (`bun run new:tool <name>`):
 * 一条命令自动完成全部跨仓登记动作:
 * 1. 生成标准双包 (`packages/<name>` + `packages/<name>-cli`) 或 `--single` 单包目录与源码;
 * 2. 更新根 `tsconfig.json` 的 `paths` (开发期零构建直指源码);
 * 3. 写入 `tools.manifest.json` 单一事实清单;
 * 4. 调用 `syncAllLaunchers` 与 `syncTools`, 自动生成 `bin/*` 启动器、`install.{sh,ps1}` 与同步根安装器。
 *
 * 用法:
 *   bun scripts/new-tool.ts <name> [--single] [--macos-only] [--desc-zh "..."] [--desc-en "..."] [--dry-run]
 */
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';

import { syncAllLaunchers } from './generate-launchers.ts';
import {
  type NewToolSpec,
  renderApiBuildTs,
  renderApiIndexTs,
  renderApiPackageJson,
  renderApiTestTs,
  renderCliEntryTs,
  renderCliPackageJson,
  renderCliReleaseScripts,
  renderCliTestTs,
} from './lib/new-tool-templates.ts';
import {
  TOOLS_MANIFEST_FILENAME,
  type ToolManifestEntry,
  loadToolsManifest,
} from './lib/tools-manifest.ts';
import { syncTools } from './sync-tools.ts';

export interface NewToolOptions {
  name: string;
  root?: string;
  scope?: string;
  single?: boolean;
  macosOnly?: boolean;
  descZh?: string;
  descEn?: string;
  dryRun?: boolean;
}

export interface NewToolResult {
  spec: NewToolSpec;
  createdFiles: string[];
  updatedFiles: string[];
}

const DEFAULT_ROOT = resolve(import.meta.dir, '..');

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
  const scope = (options.scope ?? '@iyowei').trim();
  if (!/^@[a-z0-9][a-z0-9._-]*$/.test(scope)) {
    throw new Error(
      `非法 --scope "${options.scope ?? ''}": 须为小写 npm scope (如 @iyowei)`,
    );
  }
  const rawDescZh = options.descZh?.trim() || `${id} 命令行工具`;
  const rawDescEn = options.descEn?.trim() || `${id} command-line tool`;
  if (/[\0\r\n]/.test(rawDescZh) || /[\0\r\n]/.test(rawDescEn)) {
    throw new Error('工具描述 (--desc-zh / --desc-en) 禁止包含换行符或 NUL');
  }
  const single = options.single === true;
  const envPrefix = id.toUpperCase().replaceAll('-', '_');
  const cliDir = single ? `packages/${id}` : `packages/${id}-cli`;
  const apiDir = single ? undefined : `packages/${id}`;
  const cliPackage = single ? id : `${scope}/${id}-cli`;
  const apiPackage = single ? undefined : `${scope}/${id}`;

  return {
    id,
    bin: id,
    scope,
    single,
    macosOnly: options.macosOnly === true,
    descZh: rawDescZh,
    descEn: rawDescEn,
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

function insertTsconfigPath(
  tsconfigText: string,
  pkgName: string,
  targetPath: string,
): string {
  if (tsconfigText.includes(`"${pkgName}"`)) return tsconfigText;
  const match = /("paths"\s*:\s*\{[\s\S]*?)(\n\s*\})/.exec(tsconfigText);
  if (match === null) {
    throw new Error('根 tsconfig.json 找不到 compilerOptions.paths 块');
  }
  const block = match[1]!;
  const trimmed = block.trimEnd();
  const needsComma = !trimmed.endsWith(',') && !trimmed.endsWith('{');
  const insertion = `${needsComma ? ',' : ''}\n      "${pkgName}": ["${targetPath}"]`;
  return (
    tsconfigText.slice(0, match.index + trimmed.length) +
    insertion +
    tsconfigText.slice(match.index + trimmed.length)
  );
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
  }
}

function buildApiFiles(
  spec: NewToolSpec,
  licenseText: string,
): Array<readonly [string, string]> {
  if (spec.apiDir === undefined || spec.apiPackage === undefined) return [];
  const d = spec.apiDir;
  return [
    [`${d}/package.json`, renderApiPackageJson(spec)],
    [
      `${d}/tsconfig.json`,
      '{\n  "extends": "../../tsconfig.json",\n  "compilerOptions": { "types": ["bun-types", "node"] },\n  "include": ["src", "scripts"]\n}\n',
    ],
    [
      `${d}/tsconfig.build.json`,
      '{\n  "extends": "../../tsconfig.json",\n  "compilerOptions": {\n    "types": ["node"],\n    "noEmit": false,\n    "emitDeclarationOnly": true,\n    "declaration": true,\n    "rootDir": "src",\n    "outDir": "dist"\n  },\n  "include": ["src/**/*.ts"],\n  "exclude": ["src/**/*.test.ts", "scripts"]\n}\n',
    ],
    [`${d}/src/index.ts`, renderApiIndexTs(spec)],
    [`${d}/src/index.test.ts`, renderApiTestTs(spec)],
    [`${d}/scripts/build.ts`, renderApiBuildTs(spec)],
    [
      `${d}/scripts/verify-release.ts`,
      [
        "import { existsSync } from 'node:fs';",
        "import { dirname, join, resolve } from 'node:path';",
        "import { fileURLToPath } from 'node:url';",
        '',
        "const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');",
        'if (',
        "  !existsSync(join(root, 'dist/index.js')) ||",
        "  !existsSync(join(root, 'dist/index.d.ts'))",
        ') {',
        "  process.stderr.write('Missing dist build outputs\\n');",
        '  process.exit(1);',
        '}',
        '',
      ].join('\n'),
    ],
    [`${d}/README.md`, `# ${spec.apiPackage}\n\n${spec.descEn}.\n`],
    [`${d}/README.zh-CN.md`, `# ${spec.apiPackage}\n\n${spec.descZh}。\n`],
    [`${d}/CHANGELOG.md`, '# Changelog\n'],
    [`${d}/LICENSE`, licenseText],
  ];
}

function buildCliFiles(
  spec: NewToolSpec,
  sharedVersions: Readonly<{ i18n: string; updater: string }>,
  licenseText: string,
): Array<readonly [string, string]> {
  const d = spec.cliDir;
  const relScripts = renderCliReleaseScripts(spec);
  return [
    [`${d}/package.json`, renderCliPackageJson(spec, sharedVersions)],
    [
      `${d}/tsconfig.json`,
      '{\n  "extends": "../../tsconfig.json",\n  "compilerOptions": { "types": ["bun-types", "node"] },\n  "include": ["src", "scripts", "bin"]\n}\n',
    ],
    [`${d}/src/cli.ts`, renderCliEntryTs(spec)],
    [`${d}/src/cli.test.ts`, renderCliTestTs(spec)],
    [`${d}/scripts/release-artifact.ts`, relScripts.releaseArtifact],
    [`${d}/scripts/write-dist-manifest.ts`, relScripts.writeDistManifest],
    [`${d}/scripts/verify-release.ts`, relScripts.verifyRelease],
    [`${d}/README.md`, `# ${spec.cliPackage}\n\n${spec.descEn}.\n`],
    [`${d}/README.zh-CN.md`, `# ${spec.cliPackage}\n\n${spec.descZh}。\n`],
    [`${d}/CHANGELOG.md`, '# Changelog\n'],
    [`${d}/LICENSE`, licenseText],
  ];
}

function appendReadmePackageEntry(
  root: string,
  relFile: 'README.md' | 'README.zh-CN.md',
  heading: string,
  line: string,
  marker: string,
): boolean {
  const abs = join(root, relFile);
  if (!existsSync(abs)) return false;
  const before = readFileSync(abs, 'utf8');
  if (before.includes(marker)) return false;
  const headingIdx = before.indexOf(heading);
  if (headingIdx === -1) return false;
  const nextSectionIdx = before.indexOf('\n## ', headingIdx + heading.length);
  const insertAt = nextSectionIdx === -1 ? before.length : nextSectionIdx;
  const prefix = before.slice(0, insertAt).trimEnd();
  const suffix = before.slice(insertAt);
  const after = `${prefix}\n${line}\n${suffix.startsWith('\n') ? suffix : `\n${suffix}`}`;
  writeFileSync(abs, after, 'utf8');
  return true;
}

/** 创建新工具并自动同步全仓清单、tsconfig、启动器、README 索引与安装器 */
export function scaffoldNewTool(options: NewToolOptions): NewToolResult {
  const root = options.root ?? DEFAULT_ROOT;
  const dryRun = options.dryRun === true;
  const manifest = loadToolsManifest(root);
  const spec = buildNewToolSpec(options, manifest.repo);

  if (manifest.tools.some((t) => t.id === spec.id || t.bin === spec.bin)) {
    throw new Error(`工具 "${spec.id}" 已登记在 ${TOOLS_MANIFEST_FILENAME} 中`);
  }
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

  writeBatch(root, buildApiFiles(spec, licenseText), dryRun, createdFiles);
  writeBatch(
    root,
    buildCliFiles(spec, sharedVersions, licenseText),
    dryRun,
    createdFiles,
  );

  const newEntry: ToolManifestEntry = {
    id: spec.id,
    bin: spec.bin,
    package: spec.cliPackage,
    ...(spec.apiPackage !== undefined ? { apiPackage: spec.apiPackage } : {}),
    cliDir: spec.cliDir,
    ...(spec.apiDir !== undefined ? { apiDir: spec.apiDir } : {}),
    envPrefix: spec.envPrefix,
    aliases: spec.single
      ? [spec.id]
      : [spec.id, `${spec.id}-cli`, spec.cliPackage],
    platforms: spec.macosOnly ? ['darwin'] : ['darwin', 'linux', 'win32'],
    entryFile: `${spec.bin}.mjs`,
    distFile: 'cli.js',
    descZh: spec.descZh,
    descEn: spec.descEn,
    homebrew: {
      desc:
        spec.descEn.slice(0, 80).replace(/\.+$/, '').trim() ||
        `${spec.id} command-line tool`,
      macosOnly: spec.macosOnly,
    },
  };

  if (!dryRun) {
    if (spec.apiPackage !== undefined && spec.apiDir !== undefined) {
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

    const updatedManifest = {
      ...manifest,
      tools: [...manifest.tools, newEntry],
    };
    const compactManifestJson = `${JSON.stringify(
      updatedManifest,
      null,
      2,
    ).replace(/\[\n(\s+)"([^"]+)"(?:,\n\s+"([^"]+)")*\n\s+\]/g, (block) => {
      const items = [...block.matchAll(/"([^"]+)"/g)].map((m) => `"${m[1]}"`);
      const inline = `[${items.join(', ')}]`;
      return inline.length <= 58 ? inline : block;
    })}\n`;
    writeFileSync(
      join(root, TOOLS_MANIFEST_FILENAME),
      compactManifestJson,
      'utf8',
    );
    updatedFiles.push(TOOLS_MANIFEST_FILENAME);

    updatedFiles.push(...syncAllLaunchers({ root }).updated);
    const toolRes = syncTools({ root });
    if (toolRes.errors.length > 0) {
      throw new Error(`同步工具清单失败: ${toolRes.errors.join('; ')}`);
    }
    updatedFiles.push(...toolRes.updated);

    const apiEnRef =
      spec.apiPackage !== undefined && spec.apiDir !== undefined
        ? ` (API: [\`${spec.apiPackage}\`](${spec.apiDir}/README.md))`
        : '';
    const apiZhRef =
      spec.apiPackage !== undefined && spec.apiDir !== undefined
        ? ` (可编程 API 见 [\`${spec.apiPackage}\`](${spec.apiDir}/README.zh-CN.md))`
        : '';
    if (
      appendReadmePackageEntry(
        root,
        'README.md',
        '## Packages',
        `- **\`${spec.cliPackage}\`**: ${spec.descEn}; install and usage live in its [README](${spec.cliDir}/README.md)${apiEnRef}.`,
        `${spec.cliDir}/README.md`,
      )
    ) {
      updatedFiles.push('README.md');
    }
    if (
      appendReadmePackageEntry(
        root,
        'README.zh-CN.md',
        '## 包',
        `- **\`${spec.cliPackage}\`**: ${spec.descZh}, 安装与用法见 [README](${spec.cliDir}/README.zh-CN.md)${apiZhRef}。`,
        `${spec.cliDir}/README.zh-CN.md`,
      )
    ) {
      updatedFiles.push('README.zh-CN.md');
    }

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
  }

  return { spec, createdFiles, updatedFiles };
}

function parseCliArgs(argv: readonly string[]): NewToolOptions {
  let name = '';
  let single = false;
  let macosOnly = false;
  let dryRun = false;
  let descZh: string | undefined;
  let descEn: string | undefined;
  let scope: string | undefined;

  for (let i = 0; i < argv.length; i += 1) {
    const a = argv[i]!;
    if (a === '-h' || a === '--help') {
      process.stdout.write(
        '用法: bun run new:tool <name> [--single] [--macos-only] [--scope @iyowei] [--desc-zh "..."] [--desc-en "..."] [--dry-run]\n',
      );
      process.exit(0);
    }
    if (a === '--single') {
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
    throw new Error('请指定新工具名称, 例如: bun run new:tool my-tool');
  }
  return { name, single, macosOnly, dryRun, descZh, descEn, scope };
}

function main(): void {
  const opts = parseCliArgs(process.argv.slice(2));
  const res = scaffoldNewTool(opts);
  const tag = opts.dryRun === true ? '[dry-run] 计划' : '已完成';
  process.stdout.write(
    `${tag}新增工具 ${res.spec.id} (${res.spec.cliPackage}): 创建 ${res.createdFiles.length} 份文件, 同步 ${res.updatedFiles.length} 份配置/安装器。\n`,
  );
  if (opts.dryRun !== true) {
    process.stdout.write(
      '下一步: 运行 bun install && bun run ci 验证全链路。\n',
    );
  }
}

if (import.meta.main) main();
