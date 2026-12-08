/**
 * Homebrew Formula 生成、纯 JS 离线捆绑包装配、语法验证与 Tap 同步脚本 (`iyowei/homebrew-tap`)。
 *
 * 用法:
 * - `bun scripts/homebrew-formula.ts list`
 * - `bun scripts/homebrew-formula.ts generate [--out-dir <dir>] [--tool <name>] [--registry <url>] [--release-repo <o/r>] [--from-local] [--with-readme] [--verify-ruby]`
 * - `bun scripts/homebrew-formula.ts bundle --tool <name> --out-dir <dir> [--from-local] [--offline-workspace-deps] [--registry <url>]`
 * - `bun scripts/homebrew-formula.ts sync [--tap-repo <o/r>] [--release-repo <o/r>] [--branch <name>] [--tool <name>] [--registry <url>] [--dry-run] [--verify-ruby]`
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
  HOMEBREW_CLI_HELP,
  type HomebrewCliFlags,
  parseHomebrewCliFlags,
} from './lib/homebrew-cli-args.ts';
import {
  type DiscoveredHomebrewCli,
  type HomebrewFormulaSpec,
  buildGithubReleaseAssetUrl,
  buildHomebrewBundleAssetName,
  buildNpmTarballUrl,
  discoverHomebrewClis,
  renderHomebrewFormula,
  renderTapReadme,
} from './lib/homebrew-formula-core.ts';
import { resolveOfflineBundleFormulaSpec } from './lib/homebrew-github-release.ts';
import {
  assertHttpUrl,
  assertSafeGithubRepo,
  maskSecrets,
} from './lib/homebrew-http.ts';
import {
  HOMEBREW_NATIVE_TARGETS,
  type NativeTarget,
} from './lib/homebrew-native-bundle.ts';
import {
  buildFormulaSpec,
  resolvePublishedFormulaSpec,
  resolvePublishedNpmTarball,
} from './lib/homebrew-npm-fetch.ts';
import {
  assembleOfflineHomebrewBundle,
  copyWorkspaceRuntimeDeps,
  packLocalWorkspaceCliTarball,
} from './lib/homebrew-offline-bundle.ts';
import { platformAssetSuffix } from './lib/homebrew-platform-assets.ts';
import { buildPreviewPlatformFormulaSpec } from './lib/homebrew-platform-spec.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const PLACEHOLDER_SHA256 = '0'.repeat(64);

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
  flags: HomebrewCliFlags,
  mode: { fromLocal: boolean; uploadToRelease: boolean },
): Promise<HomebrewFormulaSpec[]> {
  const githubToken = process.env.GITHUB_TOKEN?.trim();
  const specs: HomebrewFormulaSpec[] = [];
  for (const cli of targets) {
    if (mode.fromLocal) {
      if (
        cli.bundleMode === 'offline-bundle' &&
        (cli.nativeScopes?.length ?? 0) > 0
      ) {
        specs.push(
          buildPreviewPlatformFormulaSpec(
            cli,
            flags.releaseRepo,
            PLACEHOLDER_SHA256,
          ),
        );
        continue;
      }
      const url =
        cli.bundleMode === 'offline-bundle'
          ? buildGithubReleaseAssetUrl(
              flags.releaseRepo,
              cli.packageName,
              cli.workspaceVersion,
              cli.formula,
            )
          : buildNpmTarballUrl(
              cli.packageName,
              cli.workspaceVersion,
              flags.registry,
            );
      specs.push(
        buildFormulaSpec(cli, cli.workspaceVersion, url, PLACEHOLDER_SHA256),
      );
      continue;
    }
    if (cli.bundleMode === 'offline-bundle') {
      specs.push(
        await resolveOfflineBundleFormulaSpec(cli, {
          registry: flags.registry,
          releaseRepo: flags.releaseRepo,
          githubToken,
          uploadToRelease: mode.uploadToRelease,
          requireWorkspaceVersion: !flags.allowStale,
          waitTimeoutMs: flags.waitSeconds * 1000,
        }),
      );
      continue;
    }
    specs.push(
      await resolvePublishedFormulaSpec(cli, {
        registry: flags.registry,
        requireWorkspaceVersion: !flags.allowStale,
        waitTimeoutMs: flags.waitSeconds * 1000,
      }),
    );
  }
  return specs;
}

async function runGenerate(flags: HomebrewCliFlags): Promise<void> {
  assertHttpUrl(flags.registry, '--registry');
  assertSafeGithubRepo(flags.releaseRepo, '--release-repo');
  const targets = selectTargetClis(discoverHomebrewClis(REPO_ROOT), flags.tool);
  const specs = await resolveSpecs(targets, flags, {
    fromLocal: flags.fromLocal,
    uploadToRelease: false,
  });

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
      if (tmpDir !== undefined) {
        rmSync(tmpDir, { recursive: true, force: true });
      }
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

async function runBundle(flags: HomebrewCliFlags): Promise<void> {
  assertHttpUrl(flags.registry, '--registry');
  if (flags.outDir === undefined) {
    throw new Error('bundle 子命令必须指定 --out-dir <dir>');
  }
  if (flags.offlineWorkspaceDeps && !flags.fromLocal) {
    throw new Error('--offline-workspace-deps 仅允许配合 --from-local 使用');
  }
  const all = discoverHomebrewClis(REPO_ROOT);
  const selected = selectTargetClis(all, flags.tool).filter(
    (c) => c.bundleMode === 'offline-bundle',
  );
  if (selected.length === 0) {
    throw new Error(
      flags.tool !== undefined
        ? `工具 "${flags.tool}" 不是 offline-bundle 模式 (无需装配离线依赖捆绑包)`
        : '当前没有声明 offline-bundle 模式的 CLI 工具',
    );
  }
  const outRoot = resolve(flags.outDir);
  mkdirSync(outRoot, { recursive: true });

  for (const cli of selected) {
    let version = cli.workspaceVersion;
    let npmTgzBytes: Uint8Array;
    if (flags.fromLocal) {
      npmTgzBytes = packLocalWorkspaceCliTarball(REPO_ROOT, cli);
    } else {
      const published = await resolvePublishedNpmTarball(cli, {
        registry: flags.registry,
        requireWorkspaceVersion: !flags.allowStale,
        waitTimeoutMs: flags.waitSeconds * 1000,
      });
      version = published.version;
      npmTgzBytes = published.bytes;
    }

    const targets: ReadonlyArray<NativeTarget | undefined> =
      (cli.nativeScopes?.length ?? 0) > 0
        ? HOMEBREW_NATIVE_TARGETS
        : [undefined];
    for (const target of targets) {
      const bundle = await assembleOfflineHomebrewBundle({
        cli,
        version,
        npmTgzBytes,
        registry: flags.registry,
        ...(target !== undefined ? { target } : {}),
        ...(flags.offlineWorkspaceDeps
          ? {
              installDepsFn: (pkgDir: string) =>
                copyWorkspaceRuntimeDeps(REPO_ROOT, pkgDir),
            }
          : {}),
      });

      const assetName = buildHomebrewBundleAssetName(
        cli.formula,
        version,
        target === undefined ? undefined : platformAssetSuffix(target),
      );
      const outPath = join(outRoot, assetName);
      const shaPath = `${outPath}.sha256`;
      writeFileSync(outPath, bundle.tarGzBytes);
      writeFileSync(shaPath, `${bundle.sha256}  ${assetName}\n`, 'utf8');
      const mib = (bundle.tarGzBytes.byteLength / (1024 * 1024)).toFixed(2);
      const nativeNote =
        target === undefined
          ? '0 原生二进制'
          : `仅含 ${target.os}-${target.cpu} 原生预编译包`;
      process.stdout.write(
        `✓ 写入 ${outPath} (${mib} MiB, ${bundle.audit.fileCount} 文件, ${bundle.audit.packageCount} 依赖包, ${nativeNote})\n`,
      );
      process.stdout.write(`✓ 写入 ${shaPath} (sha256=${bundle.sha256})\n`);
    }
  }
}

async function runSync(flags: HomebrewCliFlags): Promise<void> {
  assertHttpUrl(flags.registry, '--registry');
  assertSafeGithubRepo(flags.tapRepo, '--tap-repo');
  assertSafeGithubRepo(flags.releaseRepo, '--release-repo');
  const targets = selectTargetClis(discoverHomebrewClis(REPO_ROOT), flags.tool);
  const specs = await resolveSpecs(targets, flags, {
    fromLocal: false,
    uploadToRelease: !flags.dryRun,
  });
  const token = process.env.HOMEBREW_TAP_TOKEN?.trim();
  const secrets = [token, process.env.GITHUB_TOKEN];
  let remoteUrl = flags.ssh
    ? `git@github.com:${flags.tapRepo}.git`
    : `https://github.com/${flags.tapRepo}.git`;
  if (token !== undefined && token !== '') {
    remoteUrl = `https://x-access-token:${token}@github.com/${flags.tapRepo}.git`;
  }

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
        `克隆 ${flags.tapRepo} (${flags.branch}) 失败: ${maskSecrets(cloneRes.stderr, secrets).trim()}`,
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
        `推送 ${flags.tapRepo} 失败: ${maskSecrets(pushRes.stderr, secrets).trim()}`,
      );
    }
    process.stdout.write(`✓ 已同步至 ${flags.tapRepo}: ${summary}\n`);
  } finally {
    rmSync(tmpRoot, { recursive: true, force: true });
  }
}

async function main(): Promise<void> {
  const flags = parseHomebrewCliFlags(process.argv.slice(2));
  if (flags.subcommand === 'help') {
    process.stdout.write(HOMEBREW_CLI_HELP);
    return;
  }
  if (flags.subcommand === 'list') {
    for (const cli of discoverHomebrewClis(REPO_ROOT)) {
      const tag = cli.eligible ? '[eligible]' : '[skipped] ';
      const plat = cli.macosOnly ? 'macOS' : 'macOS/Linux';
      const modeTag =
        cli.bundleMode === 'npm-tarball' ? '' : `, ${cli.bundleMode}`;
      const detail = cli.eligible
        ? `${cli.packageName}@${cli.workspaceVersion} (${plat}${modeTag})`
        : `${cli.packageName}@${cli.workspaceVersion} — ${cli.skipReason}`;
      process.stdout.write(`${tag} ${cli.formula.padEnd(12)} ${detail}\n`);
    }
    return;
  }
  if (flags.subcommand === 'generate') {
    await runGenerate(flags);
    return;
  }
  if (flags.subcommand === 'bundle') {
    await runBundle(flags);
    return;
  }
  await runSync(flags);
}

if (import.meta.main) {
  main().catch((error: unknown) => {
    const raw = error instanceof Error ? error.message : String(error);
    const safe = maskSecrets(raw, [
      process.env.HOMEBREW_TAP_TOKEN,
      process.env.GITHUB_TOKEN,
    ]);
    process.stderr.write(`错误: ${safe}\n`);
    process.exitCode = 1;
  });
}
