/**
 * Homebrew Formula 生成、语法验证与 Tap 同步脚本 (`iyowei/homebrew-tap`)。
 *
 * 用法:
 * - `bun scripts/homebrew-formula.ts list`
 * - `bun scripts/homebrew-formula.ts generate [--out-dir <dir>] [--tool <name>] [--registry <url>] [--from-local] [--with-readme] [--verify-ruby]`
 * - `bun scripts/homebrew-formula.ts sync [--tap-repo <owner/repo>] [--branch <name>] [--tool <name>] [--registry <url>] [--dry-run] [--verify-ruby]`
 */
import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  DEFAULT_NPM_REGISTRY,
  DEFAULT_TAP_REPO,
  type DiscoveredHomebrewCli,
  type HomebrewFormulaSpec,
  buildNpmTarballUrl,
  computeSha256Hex,
  discoverHomebrewClis,
  renderHomebrewFormula,
  renderTapReadme,
  verifyTarballIntegrityOrShasum,
} from './lib/homebrew-formula-core.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const PLACEHOLDER_SHA256 = '0'.repeat(64);
const FETCH_TIMEOUT_MS = 20_000;

interface CliFlags {
  subcommand: 'list' | 'generate' | 'sync' | 'help';
  outDir?: string;
  tool?: string;
  registry: string;
  tapRepo: string;
  branch: string;
  fromLocal: boolean;
  withReadme: boolean;
  verifyRuby: boolean;
  dryRun: boolean;
  ssh: boolean;
}

const HELP_TEXT = [
  'Homebrew Formula 生成与 Tap 同步工具',
  '',
  '用法:',
  '  bun scripts/homebrew-formula.ts list',
  '  bun scripts/homebrew-formula.ts generate [--out-dir <dir>] [--tool <name>] [--registry <url>] [--from-local] [--with-readme] [--verify-ruby]',
  '  bun scripts/homebrew-formula.ts sync [--tap-repo <owner/repo>] [--branch <name>] [--tool <name>] [--registry <url>] [--dry-run] [--verify-ruby]',
  '',
  '选项:',
  '  --out-dir <dir>       输出目录 (generate 指定时写入 <dir>/Formula/<name>.rb)',
  '  --tool <name>         仅处理指定单个工具 (如 fan / sweep / codd)',
  `  --registry <url>      npm registry 地址 (默认 ${DEFAULT_NPM_REGISTRY})`,
  `  --tap-repo <o/r>      Homebrew Tap GitHub 仓库 (默认 ${DEFAULT_TAP_REPO})`,
  '  --branch <name>       Tap 目标分支 (默认 main)',
  '  --from-local          离线模式: 使用工作区版本与占位 SHA-256 生成 (本地预览/语法校验)',
  '  --with-readme         同步在输出目录根生成 Tap README.md',
  '  --verify-ruby         对生成的每个 .rb 文件调用 ruby -c 执行语法检查',
  '  --dry-run             仅生成并显示 git diff 摘要, 不推送远端 Tap 仓库',
  '  --ssh                 sync 时使用 git@github.com SSH 协议克隆与推送',
  '  -h, --help            显示本帮助',
  '',
].join('\n');

function parseFlags(argv: readonly string[]): CliFlags {
  const flags: CliFlags = {
    subcommand: 'help',
    registry: DEFAULT_NPM_REGISTRY,
    tapRepo: DEFAULT_TAP_REPO,
    branch: 'main',
    fromLocal: false,
    withReadme: false,
    verifyRuby: false,
    dryRun: false,
    ssh: false,
  };
  const first = argv[0];
  if (
    first === undefined ||
    first === '-h' ||
    first === '--help' ||
    first === 'help'
  ) {
    return flags;
  }
  if (first !== 'list' && first !== 'generate' && first !== 'sync') {
    throw new Error(`未知子命令: ${first} (支持 list | generate | sync)`);
  }
  flags.subcommand = first;

  const boolMap: Readonly<
    Record<string, 'fromLocal' | 'withReadme' | 'verifyRuby' | 'dryRun' | 'ssh'>
  > = {
    '--from-local': 'fromLocal',
    '--with-readme': 'withReadme',
    '--verify-ruby': 'verifyRuby',
    '--dry-run': 'dryRun',
    '--ssh': 'ssh',
  };
  const valMap: Readonly<
    Record<string, 'outDir' | 'tool' | 'registry' | 'tapRepo' | 'branch'>
  > = {
    '--out-dir': 'outDir',
    '--tool': 'tool',
    '--registry': 'registry',
    '--tap-repo': 'tapRepo',
    '--branch': 'branch',
  };

  for (let i = 1; i < argv.length; i += 1) {
    const arg = argv[i]!;
    if (arg === '-h' || arg === '--help') {
      flags.subcommand = 'help';
      return flags;
    }
    const boolKey = boolMap[arg];
    if (boolKey !== undefined) {
      flags[boolKey] = true;
      continue;
    }
    const valKey = valMap[arg];
    if (valKey !== undefined) {
      const val = argv[i + 1];
      if (val === undefined || val.startsWith('-')) {
        throw new Error(`选项 ${arg} 缺少取值`);
      }
      flags[valKey] = val;
      i += 1;
      continue;
    }
    throw new Error(`未知参数: ${arg}`);
  }
  return flags;
}

function toFormulaSpec(
  cli: DiscoveredHomebrewCli,
  version: string,
  tarballUrl: string,
  sha256: string,
): HomebrewFormulaSpec {
  return {
    formula: cli.formula,
    packageName: cli.packageName,
    version,
    desc: cli.desc,
    homepage: cli.homepage,
    tarballUrl,
    sha256,
    license: cli.license,
    binRel: cli.binRel,
    macosOnly: cli.macosOnly,
    ...(cli.caveats !== undefined ? { caveats: cli.caveats } : {}),
    testHelpMatch: cli.testHelpMatch,
  };
}

async function resolvePublishedFormulaSpec(
  cli: DiscoveredHomebrewCli,
  registry: string,
): Promise<HomebrewFormulaSpec> {
  const base = registry.replace(/\/+$/, '');
  const metaUrl = `${base}/${encodeURIComponent(cli.packageName)}/latest`;
  const metaRes = await fetch(metaUrl, {
    headers: { Accept: 'application/json' },
    signal: AbortSignal.timeout(FETCH_TIMEOUT_MS),
  });
  if (!metaRes.ok) {
    throw new Error(
      `查询 ${cli.packageName}@latest 失败 (HTTP ${metaRes.status}, ${metaUrl})`,
    );
  }
  const meta = (await metaRes.json()) as {
    version?: unknown;
    dist?: { tarball?: unknown; integrity?: unknown; shasum?: unknown };
  };
  const version = typeof meta.version === 'string' ? meta.version.trim() : '';
  const tarballUrl =
    typeof meta.dist?.tarball === 'string'
      ? meta.dist.tarball.trim()
      : buildNpmTarballUrl(cli.packageName, version, base);
  if (version === '' || !/^https?:\/\//i.test(tarballUrl)) {
    throw new Error(`npm 元数据缺少合法 version 或 tarball (${metaUrl})`);
  }

  const dlRes = await fetch(tarballUrl, {
    signal: AbortSignal.timeout(FETCH_TIMEOUT_MS),
  });
  if (!dlRes.ok) {
    throw new Error(`下载 ${tarballUrl} 失败 (HTTP ${dlRes.status})`);
  }
  const bytes = new Uint8Array(await dlRes.arrayBuffer());
  verifyTarballIntegrityOrShasum(
    bytes,
    typeof meta.dist?.integrity === 'string' ? meta.dist.integrity : undefined,
    typeof meta.dist?.shasum === 'string' ? meta.dist.shasum : undefined,
    `${cli.packageName}@${version}`,
  );
  return toFormulaSpec(cli, version, tarballUrl, computeSha256Hex(bytes));
}

function verifyRubySyntax(files: readonly string[]): void {
  for (const file of files) {
    const res = spawnSync('ruby', ['-c', file], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 20_000,
    });
    if (res.error !== undefined) {
      throw new Error(`ruby 语法校验启动失败 (${file}): ${res.error.message}`);
    }
    if (res.status !== 0) {
      throw new Error(
        `ruby 语法校验未通过 (${file}): ${(res.stderr || res.stdout).trim()}`,
      );
    }
  }
}

function selectTargetClis(
  all: readonly DiscoveredHomebrewCli[],
  tool?: string,
): DiscoveredHomebrewCli[] {
  if (tool === undefined) return all.filter((c) => c.eligible);
  const hit = all.find((c) => c.formula === tool || c.packageName === tool);
  if (hit === undefined) throw new Error(`工作区中未找到 CLI 工具: "${tool}"`);
  if (!hit.eligible) {
    throw new Error(
      `工具 "${hit.formula}" (${hit.packageName}) 暂不符合 Homebrew 离线 Formula 条件: ${hit.skipReason ?? '未知'}`,
    );
  }
  return [hit];
}

function runGit(
  cwd: string,
  args: readonly string[],
): { status: number; stdout: string; stderr: string } {
  const res = spawnSync('git', [...args], {
    cwd,
    env: process.env,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 60_000,
  });
  if (res.error !== undefined) {
    throw new Error(`git ${args[0] ?? ''} 执行失败: ${res.error.message}`);
  }
  return {
    status: res.status ?? 1,
    stdout: res.stdout ?? '',
    stderr: res.stderr ?? '',
  };
}

async function resolveSpecs(
  targets: readonly DiscoveredHomebrewCli[],
  registry: string,
  fromLocal: boolean,
): Promise<HomebrewFormulaSpec[]> {
  const specs: HomebrewFormulaSpec[] = [];
  for (const cli of targets) {
    specs.push(
      fromLocal
        ? toFormulaSpec(
            cli,
            cli.workspaceVersion,
            buildNpmTarballUrl(cli.packageName, cli.workspaceVersion, registry),
            PLACEHOLDER_SHA256,
          )
        : await resolvePublishedFormulaSpec(cli, registry),
    );
  }
  return specs;
}

async function runGenerate(flags: CliFlags): Promise<void> {
  const targets = selectTargetClis(discoverHomebrewClis(REPO_ROOT), flags.tool);
  const specs = await resolveSpecs(targets, flags.registry, flags.fromLocal);

  if (flags.outDir === undefined) {
    const tmpDir = flags.verifyRuby
      ? makeTmpRoot('homebrew-verify-')
      : undefined;
    try {
      const files: string[] = [];
      for (const spec of specs) {
        const rb = renderHomebrewFormula(spec);
        process.stdout.write(`# Formula/${spec.formula}.rb\n${rb}\n`);
        if (tmpDir !== undefined) {
          const tmpFile = join(tmpDir, `${spec.formula}.rb`);
          writeFileSync(tmpFile, rb, 'utf8');
          files.push(tmpFile);
        }
      }
      if (flags.verifyRuby && files.length > 0) {
        verifyRubySyntax(files);
        process.stderr.write(
          `ruby -c 语法校验全绿 ✓ (${files.length} 个 Formula)\n`,
        );
      }
    } finally {
      if (tmpDir !== undefined)
        rmSync(tmpDir, { recursive: true, force: true });
    }
    return;
  }

  const outRoot = resolve(flags.outDir);
  const formulaDir = join(outRoot, 'Formula');
  mkdirSync(formulaDir, { recursive: true });
  const written = specs.map((spec) => {
    const targetPath = join(formulaDir, `${spec.formula}.rb`);
    writeFileSync(targetPath, renderHomebrewFormula(spec), 'utf8');
    process.stdout.write(
      `✓ 写入 ${targetPath} (${spec.packageName}@${spec.version})\n`,
    );
    return targetPath;
  });
  if (flags.withReadme) {
    const readmePath = join(outRoot, 'README.md');
    writeFileSync(readmePath, renderTapReadme(specs, flags.tapRepo), 'utf8');
    process.stdout.write(`✓ 写入 ${readmePath}\n`);
  }
  if (flags.verifyRuby) {
    verifyRubySyntax(written);
    process.stdout.write(
      `✓ ruby -c 语法校验全绿 (${written.length} 个 Formula)\n`,
    );
  }
}

async function runSync(flags: CliFlags): Promise<void> {
  if (!/^[a-z0-9._-]+\/[a-z0-9._-]+$/i.test(flags.tapRepo)) {
    throw new Error(`非法 --tap-repo 参数: "${flags.tapRepo}"`);
  }
  const targets = selectTargetClis(discoverHomebrewClis(REPO_ROOT), flags.tool);
  const specs = await resolveSpecs(targets, flags.registry, false);
  const token = process.env.HOMEBREW_TAP_TOKEN?.trim();
  let remoteUrl = flags.ssh
    ? `git@github.com:${flags.tapRepo}.git`
    : `https://github.com/${flags.tapRepo}.git`;
  if (token !== undefined && token !== '') {
    remoteUrl = `https://x-access-token:${token}@github.com/${flags.tapRepo}.git`;
  }
  const mask = (text: string): string =>
    token ? text.replaceAll(token, '***') : text;

  const tmpRoot = makeTmpRoot('homebrew-tap-sync-');
  const cloneDir = join(tmpRoot, 'tap');
  try {
    const cloneRes = runGit(tmpRoot, [
      'clone',
      '--depth',
      '1',
      '--branch',
      flags.branch,
      remoteUrl,
      cloneDir,
    ]);
    if (cloneRes.status !== 0) {
      throw new Error(
        `克隆 ${flags.tapRepo} (${flags.branch}) 失败: ${mask(cloneRes.stderr).trim()}`,
      );
    }

    const formulaDir = join(cloneDir, 'Formula');
    mkdirSync(formulaDir, { recursive: true });
    const written = specs.map((spec) => {
      const p = join(formulaDir, `${spec.formula}.rb`);
      writeFileSync(p, renderHomebrewFormula(spec), 'utf8');
      return p;
    });
    const managedNames = new Set(specs.map((s) => `${s.formula}.rb`));
    const hasForeignFormula = readdirSync(formulaDir).some(
      (f) => f.endsWith('.rb') && !managedNames.has(f),
    );
    if (flags.tool === undefined && (!hasForeignFormula || flags.withReadme)) {
      writeFileSync(
        join(cloneDir, 'README.md'),
        renderTapReadme(specs, flags.tapRepo),
        'utf8',
      );
    }
    if (flags.verifyRuby) {
      verifyRubySyntax(written);
      process.stdout.write(
        `✓ ruby -c 语法校验全绿 (${written.length} 个 Formula)\n`,
      );
    }

    const status = runGit(cloneDir, ['status', '--porcelain']);
    const summary = specs.map((s) => `${s.formula}@${s.version}`).join(', ');
    if (status.stdout.trim() === '') {
      process.stdout.write(
        `✓ ${flags.tapRepo} 已是最新状态, 无需提交 (${summary})\n`,
      );
      return;
    }
    if (flags.dryRun) {
      const diff = runGit(cloneDir, ['diff']);
      process.stdout.write(
        `[dry-run] 检测到变更:\n${status.stdout}\n${diff.stdout}\n`,
      );
      return;
    }

    runGit(cloneDir, [
      'config',
      'user.name',
      process.env.GIT_AUTHOR_NAME?.trim() || 'github-actions[bot]',
    ]);
    runGit(cloneDir, [
      'config',
      'user.email',
      process.env.GIT_AUTHOR_EMAIL?.trim() ||
        '41898282+github-actions[bot]@users.noreply.github.com',
    ]);
    runGit(cloneDir, [
      'add',
      'Formula',
      ...(existsSync(join(cloneDir, 'README.md')) ? ['README.md'] : []),
    ]);
    const commitRes = runGit(cloneDir, [
      'commit',
      '-m',
      `chore(formula): sync ${summary}`,
    ]);
    if (commitRes.status !== 0) {
      throw new Error(`提交 Tap 变更失败: ${commitRes.stderr.trim()}`);
    }
    const pushRes = runGit(cloneDir, ['push', 'origin', flags.branch]);
    if (pushRes.status !== 0) {
      throw new Error(
        `推送 ${flags.tapRepo} 失败: ${mask(pushRes.stderr).trim()}`,
      );
    }
    process.stdout.write(`✓ 已同步至 ${flags.tapRepo}: ${summary}\n`);
  } finally {
    rmSync(tmpRoot, { recursive: true, force: true });
  }
}

async function main(): Promise<void> {
  const flags = parseFlags(process.argv.slice(2));
  if (flags.subcommand === 'help') {
    process.stdout.write(HELP_TEXT);
    return;
  }
  if (flags.subcommand === 'list') {
    for (const cli of discoverHomebrewClis(REPO_ROOT)) {
      const tag = cli.eligible ? '[eligible]' : '[skipped] ';
      const plat = cli.macosOnly ? 'macOS' : 'macOS/Linux';
      const detail = cli.eligible
        ? `${cli.packageName}@${cli.workspaceVersion} (${plat})`
        : `${cli.packageName}@${cli.workspaceVersion} — ${cli.skipReason}`;
      process.stdout.write(`${tag} ${cli.formula.padEnd(12)} ${detail}\n`);
    }
    return;
  }
  await (flags.subcommand === 'generate' ? runGenerate(flags) : runSync(flags));
}

if (import.meta.main) {
  main().catch((error: unknown) => {
    process.stderr.write(
      `错误: ${error instanceof Error ? error.message : String(error)}\n`,
    );
    process.exitCode = 1;
  });
}
