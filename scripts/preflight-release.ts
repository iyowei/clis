/**
 * 本地发布预检脚本 (对齐 Release 链的 `verify:release` 硬门禁, 提前暴露 `npm pack` 白名单漂移与 `bun.lock` 失配):
 * - 工作树干净检查 (Release 要求产物清单与干净提交一一对应);
 * - `bun.lock` 与全部工作区 `package.json` 及 npm 发布隔离配置一致性 (复用 `lint-lockfile.ts`);
 * - 对每个可发布包 (非 private 且声明 `verify:release`) 执行包级 `verify:release`
 *   (内部执行 `npm pack --dry-run` 白名单比对、`dist/manifest.json` 提交/摘要对账与发行面杂质检查);
 * - 可选 `--build` 先在当前干净 HEAD 上强制顺序重建全部产物 (刷新 dist/manifest.json, 规避 Turbo 并发资产竞争);
 * - 可选 `--packages <name,dir,...>` 仅预检指定包。
 *
 * 用法: bun scripts/preflight-release.ts [--build] [--packages <a,b>] [--help]
 * 退出码: 0 全绿; 1 检出违规或某包 verify:release 失败; 2 参数非法。
 */
import { spawnSync } from 'node:child_process';
import { join } from 'node:path';

import { filterPublishable } from './lib/npm-trust-parse.ts';
import {
  countDirtyEntries,
  previewDirtyEntries,
  readGitText,
} from './lib/release-verify.ts';
import {
  type WorkspacePackage,
  listWorkspacePackages,
} from './lib/workspace.ts';
import { REPO_ROOT } from './lint-doc-shared.ts';
import {
  checkLockfileConsistency,
  checkReleaseNpmIsolation,
} from './lint-lockfile.ts';

export interface PublishTarget {
  name: string;
  dir: string;
}

export interface PreflightArgs {
  build: boolean;
  packages: string[];
  help: boolean;
}

export interface PreflightIo {
  out: (line: string) => void;
  err: (line: string) => void;
}

export interface CommandResult {
  status: number;
  output: string;
}

export interface PreflightRuntime {
  listPackages: (root: string) => WorkspacePackage[];
  readGitStatus: (root: string) => string | null;
  lockfileIssues: (root: string) => string[];
  runBuild: (root: string) => CommandResult;
  runVerify: (root: string, target: PublishTarget) => CommandResult;
}

export interface ParseArgsResult {
  ok: boolean;
  value?: PreflightArgs;
  error?: string;
}

const USAGE = `用法: bun scripts/preflight-release.ts [--build] [--packages <name,dir,...>] [--help]

选项:
  --build                先在干净 HEAD 上强制顺序重建全部产物 (刷新 dist/manifest.json)
  --packages <list>      仅预检指定包 (逗号分隔, 支持包名 / 目录 / 目录末段)
  --help, -h             显示本帮助

不带 --packages 时预检全部可发布包 (非 private 且声明 verify:release)。`;

export function parsePreflightArgs(argv: readonly string[]): ParseArgsResult {
  const value: PreflightArgs = { build: false, packages: [], help: false };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i]!;
    if (arg === '--help' || arg === '-h') {
      value.help = true;
      continue;
    }
    if (arg === '--build') {
      value.build = true;
      continue;
    }
    if (arg === '--packages' || arg.startsWith('--packages=')) {
      const raw =
        arg === '--packages' ? argv[i + 1] : arg.slice('--packages='.length);
      if (arg === '--packages') i += 1;
      if (raw === undefined || raw.startsWith('-')) {
        return {
          ok: false,
          error: '--packages 缺少取值 (逗号分隔的包名或目录)',
        };
      }
      const items = raw
        .split(',')
        .map((item) => item.trim())
        .filter((item) => item !== '');
      if (items.length === 0) {
        return { ok: false, error: '--packages 取值不能为空' };
      }
      value.packages.push(...items);
      continue;
    }
    return { ok: false, error: `未知参数: ${arg}` };
  }
  return { ok: true, value };
}

/** 从工作区包清单筛出可发布且声明 verify:release 的预检目标 (纯函数) */
export function collectPublishTargets(
  packages: readonly WorkspacePackage[],
): PublishTarget[] {
  return filterPublishable(packages)
    .filter((pkg) => {
      const scripts = pkg.manifest.scripts;
      return (
        scripts !== null &&
        typeof scripts === 'object' &&
        typeof (scripts as Record<string, unknown>)['verify:release'] ===
          'string'
      );
    })
    .map((pkg) => ({ name: pkg.name, dir: pkg.dir }));
}

/** 按包名 / 目录 / 目录末段筛选目标 (纯函数, 大小写不敏感) */
export function selectTargets(
  targets: readonly PublishTarget[],
  filters: readonly string[],
): PublishTarget[] {
  if (filters.length === 0) return [...targets];
  const wanted = new Set(filters.map((item) => item.toLowerCase()));
  return targets.filter((target) => {
    const base = target.dir.split('/').pop() ?? target.dir;
    return (
      wanted.has(target.name.toLowerCase()) ||
      wanted.has(target.dir.toLowerCase()) ||
      wanted.has(base.toLowerCase())
    );
  });
}

const DEFAULT_IO: PreflightIo = {
  out: (line) => process.stdout.write(`${line}\n`),
  err: (line) => process.stderr.write(`${line}\n`),
};

const runCommand = (
  command: string,
  args: readonly string[],
  cwd: string,
  timeoutMs: number,
): CommandResult => {
  const result = spawnSync(command, [...args], {
    cwd,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: timeoutMs,
    maxBuffer: 32 * 1024 * 1024,
  });
  const output = `${result.stdout ?? ''}${result.stderr ?? ''}`.trim();
  if (result.error !== undefined) {
    return {
      status: 1,
      output: `${output}\n${result.error.message}`.trim(),
    };
  }
  return { status: result.status ?? 1, output };
};

const DEFAULT_RUNTIME: PreflightRuntime = {
  listPackages: (root) => listWorkspacePackages(root),
  readGitStatus: (root) => readGitText(root, ['status', '--porcelain']),
  lockfileIssues: (root) =>
    [...checkLockfileConsistency(root), ...checkReleaseNpmIsolation(root)].map(
      (item) => `[${item.workspace}] ${item.field} — ${item.message}`,
    ),
  runBuild: (root) =>
    runCommand(
      process.execPath,
      [
        'x',
        '--no-install',
        'turbo',
        'run',
        'build',
        '--force',
        '--concurrency=1',
      ],
      root,
      600_000,
    ),
  runVerify: (root, target) =>
    runCommand(
      process.execPath,
      ['run', 'verify:release'],
      join(root, target.dir),
      180_000,
    ),
};

export function runPreflight(
  options: PreflightArgs,
  root: string = REPO_ROOT,
  runtime: PreflightRuntime = DEFAULT_RUNTIME,
  io: PreflightIo = DEFAULT_IO,
): number {
  if (options.help) {
    io.out(USAGE);
    return 0;
  }

  const gitStatus = runtime.readGitStatus(root);
  if (gitStatus === null) {
    io.err('发布预检失败: 读不到 git 状态 (非 git 检出或 git 不可用)');
    return 1;
  }
  if (gitStatus.trim() !== '') {
    io.err(
      `发布预检失败: 工作树不干净 (未提交改动 ${countDirtyEntries(gitStatus)} 项: ${previewDirtyEntries(gitStatus)}), 请先干净提交再运行预检`,
    );
    return 1;
  }

  const lockIssues = runtime.lockfileIssues(root);
  if (lockIssues.length > 0) {
    io.err(
      `发布预检失败: 锁文件或发布隔离配置存在 ${lockIssues.length} 项问题:`,
    );
    for (const issue of lockIssues) io.err(`  ${issue}`);
    io.err(
      '处置: 执行 bun install --lockfile-only 刷新 bun.lock, 或按 lint:lockfile 提示补齐配置',
    );
    return 1;
  }

  if (options.build) {
    io.out('正在当前干净 HEAD 上强制顺序重建全部产物...');
    const build = runtime.runBuild(root);
    if (build.status !== 0) {
      io.err(`发布预检失败: 构建失败 (退出码 ${build.status})`);
      if (build.output !== '') io.err(build.output);
      return 1;
    }
    io.out('构建完成 ✓');
  }

  const allTargets = collectPublishTargets(runtime.listPackages(root));
  const targets = selectTargets(allTargets, options.packages);
  if (targets.length === 0) {
    io.err(
      `发布预检失败: --packages 未匹配到任何可发布包 (可用: ${allTargets.map((t) => t.name).join(', ') || '无'})`,
    );
    return 2;
  }

  const failures: Array<{ target: PublishTarget; result: CommandResult }> = [];
  for (const target of targets) {
    const result = runtime.runVerify(root, target);
    if (result.status === 0) {
      io.out(`✓ ${target.name} (${target.dir})`);
    } else {
      io.out(`✗ ${target.name} (${target.dir})`);
      failures.push({ target, result });
    }
  }

  if (failures.length > 0) {
    io.err(
      `发布预检失败: ${failures.length}/${targets.length} 个可发布包未通过 verify:release`,
    );
    for (const { target, result } of failures) {
      io.err(`--- ${target.name} (${target.dir}) exit=${result.status} ---`);
      if (result.output !== '') io.err(result.output);
    }
    io.err(
      '提示: 若报产物清单与 HEAD 不一致或产物缺失, 请在干净树运行 `bun run preflight:release --build` 后重试; 若报 npm pack 白名单漂移, 请同步更新包内 verify-release 白名单。',
    );
    return 1;
  }

  io.out(`发布预检全绿 ✓ (${targets.length} 个可发布包)`);
  return 0;
}

function main(): void {
  const parsed = parsePreflightArgs(process.argv.slice(2));
  if (!parsed.ok || parsed.value === undefined) {
    process.stderr.write(
      `发布预检参数错误: ${parsed.error ?? '未知错误'}\n\n${USAGE}\n`,
    );
    process.exitCode = 2;
    return;
  }
  process.exitCode = runPreflight(parsed.value);
}

if (import.meta.main) main();
