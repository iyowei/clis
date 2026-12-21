/**
 * 仓库级 CLI 契约一致性闸门 (跨工作区全部带 `bin` 的 CLI 包):
 * 由 `listWorkspacePackages` 自动发现工作区全部 CLI, 校验以下长期不漂移契约:
 * 1. 版本契约: `-V` / `--version` 均返回 exit 0 且输出与 package.json version 一致;
 * 2. 帮助对称与降级: `--help` ≡ `-h` (exit 0, 非空, NO_COLOR=1 时零 ANSI 转义);
 * 3. 共享子命令 (`cli-i18n` / `cli-updater`): 自动检测依赖并在中英文下核验
 *    `lang --help` / `update --help` / `uninstall --help` 均 <= 80 显示列、含统一退出码分区且零 ANSI;
 * 4. 启动器防吞参数: `bin/*.mjs` 与配对 shell/`.cmd` 包装显式转发前置 `--`;
 * 5. AI Agent 确定性 JSON 契约: `--help` 显式声明 `--json`, `--version --json` 输出
 *    `{ ok: true, version }`, 未知选项加 `--json` 退非零并在 `stderr` 输出
 *    `{ ok: false, error: { code, message } }`, 含 `cli-i18n` 时 `lang --json` 返回合法 JSON,
 *    含 `cli-updater` 时 `uninstall --help --json` 返回 `{ ok: true, help }` 且非交互 `uninstall --json` 返回结构化错误 JSON;
 * 6. npm 发布包定位契约: 全部非 `private` 包须声明 `repository.directory === pkg.dir` 且 `homepage` 指向自身包目录 (严禁指向仓库根)。
 *
 * 用法: bun scripts/lint-cli-contracts.ts
 * 退出码: 0 全绿; 1 存在契约漂移或缺失。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import {
  deriveLauncherSpec,
  expectedLauncherFiles,
} from './lib/launcher-template.ts';
import { checkAgentJsonContract } from './lib/lint-cli-json.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';
import {
  isNativeBinaryTool,
  tryLoadToolsManifest,
} from './lib/tools-manifest.ts';
import {
  type WorkspacePackage,
  listDeclaredDeps,
  listWorkspacePackages,
} from './lib/workspace.ts';
import { REPO_ROOT } from './lint-doc-shared.ts';

const ESC = String.fromCharCode(0x1b);
const ANSI_RE = new RegExp(`${ESC}\\[[0-9;]*m`);
const CJK_RE = /[\u4e00-\u9fff]/;

const FULL_WIDTH_RANGES: ReadonlyArray<readonly [number, number]> = [
  [0x1100, 0x115f],
  [0x2329, 0x232a],
  [0x2e80, 0xa4cf],
  [0xac00, 0xd7a3],
  [0xf900, 0xfaff],
  [0xfe10, 0xfe19],
  [0xfe30, 0xfe6f],
  [0xff01, 0xff60],
  [0xffe0, 0xffe6],
  [0x1f300, 0x1faff],
  [0x20000, 0x2fffd],
  [0x30000, 0x3fffd],
];

function isFullWidthCodePoint(code: number): boolean {
  return (
    code === 0x3000 ||
    FULL_WIDTH_RANGES.some(([lo, hi]) => code >= lo && code <= hi)
  );
}

function displayWidth(text: string): number {
  let width = 0;
  for (const ch of text) {
    const code = ch.codePointAt(0) ?? 0;
    if (code < 32 || (code >= 0x7f && code <= 0x9f)) continue;
    width += isFullWidthCodePoint(code) ? 2 : 1;
  }
  return width;
}

function resolveBinEntries(pkg: WorkspacePackage): Array<[string, string]> {
  const raw = pkg.manifest.bin;
  if (typeof raw === 'string') {
    const fallbackName = pkg.name.includes('/')
      ? pkg.name.split('/')[1]!
      : pkg.name;
    return [[fallbackName, raw]];
  }
  if (raw !== null && typeof raw === 'object' && !Array.isArray(raw)) {
    return Object.entries(raw as Record<string, unknown>)
      .filter((pair): pair is [string, string] => typeof pair[1] === 'string')
      .sort(([a], [b]) => a.localeCompare(b));
  }
  return [];
}

function buildIsolatedEnv(home: string): Record<string, string | undefined> {
  const clean: Record<string, string | undefined> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (k === 'CLIS_LANG' || k.endsWith('_LANG')) continue;
    clean[k] = v;
  }
  return {
    ...clean,
    HOME: home,
    USERPROFILE: home,
    APPDATA: join(home, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(home, 'AppData', 'Local'),
    XDG_CONFIG_HOME: join(home, '.config'),
    NO_COLOR: '1',
    TERM: 'dumb',
    LC_ALL: 'C',
    CI_SKIP_UPDATE_CHECK: '1',
  };
}

function runBin(
  entryAbsPath: string,
  args: readonly string[],
  env: Record<string, string | undefined>,
): { status: number | null; stdout: string; stderr: string; error?: string } {
  const res = spawnSync(process.execPath, [entryAbsPath, ...args], {
    cwd: REPO_ROOT,
    env,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 20_000,
  });
  return {
    status: res.status,
    stdout: res.stdout ?? '',
    stderr: res.stderr ?? '',
    error: res.error?.message,
  };
}

function runNativeBin(
  exeAbsPath: string,
  args: readonly string[],
  env: Record<string, string | undefined>,
): { status: number | null; stdout: string; stderr: string; error?: string } {
  const res = spawnSync(exeAbsPath, [...args], {
    cwd: REPO_ROOT,
    env,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 20_000,
  });
  return {
    status: res.status,
    stdout: res.stdout ?? '',
    stderr: res.stderr ?? '',
    error: res.error?.message,
  };
}

function checkHelpOutput(
  label: string,
  entryAbsPath: string,
  args: readonly string[],
  env: Record<string, string | undefined>,
  options: {
    maxCols?: number;
    requireExitCodes?: boolean;
    forbidCjk?: boolean;
    forbidWrappedLines?: boolean;
    runner?: typeof runBin;
  },
  violations: string[],
): string | null {
  const runner = options.runner ?? runBin;
  const res = runner(entryAbsPath, args, env);
  if (res.status !== 0) {
    violations.push(
      `${label} (${args.join(' ')}): expected exit 0, got ${String(res.status)} (${res.error ?? res.stderr.trim()})`,
    );
    return null;
  }
  const tag = `${label} (${args.join(' ')})`;
  if (res.stderr.trim() !== '') {
    violations.push(`${tag}: unexpected stderr: ${res.stderr.trim()}`);
  }
  if (ANSI_RE.test(res.stdout)) {
    violations.push(`${tag}: leaked ANSI under NO_COLOR=1`);
  }
  if (options.forbidCjk === true && CJK_RE.test(res.stdout)) {
    violations.push(`${tag}: leaked CJK characters in English mode`);
  }
  if (
    options.requireExitCodes === true &&
    !/(Exit Codes|退出码)/.test(res.stdout)
  ) {
    violations.push(`${tag}: missing Exit Codes section`);
  }
  if (options.maxCols !== undefined) {
    const home = env.HOME;
    const lines = res.stdout.split('\n');
    for (const line of lines) {
      const normalized = home ? line.replaceAll(home, '~') : line;
      // 独立 URL 行不可人工折行 (折行会破坏终端点击跳转), 仅对纯 ASCII RFC 3986 URL 豁免 80 列上限
      if (
        /^\s+https?:\/\/[A-Za-z0-9\-._~:/?#[\]@!$&'()*+,;=%]+$/.test(normalized)
      ) {
        continue;
      }
      const w = displayWidth(normalized);
      if (w > options.maxCols) {
        violations.push(
          `${tag}: line width ${w} > ${options.maxCols}: ${line}`,
        );
      }
    }
    if (options.forbidWrappedLines === true) {
      const ruleIdx = lines.findIndex((l) => l.includes('────'));
      if (ruleIdx > 0) {
        const headerLines = lines
          .slice(0, ruleIdx)
          .filter((l) => l.trim() !== '');
        if (headerLines.length > 2) {
          violations.push(
            `${tag}: header subtitle wrapped into ${headerLines.length} lines before divider`,
          );
        }
      }
      for (const line of lines) {
        if (/^ {8,}\S/.test(line)) {
          violations.push(`${tag}: soft-wrapped continuation line: ${line}`);
        }
      }
    }
  }
  return res.stdout;
}

function checkLauncherConventions(
  root: string,
  pkg: WorkspacePackage,
  binName: string,
  binRel: string,
  violations: string[],
): void {
  const pkgDir = pkg.dir;
  if (Array.isArray(pkg.manifest.files)) {
    const files = new Set(
      pkg.manifest.files.filter((x): x is string => typeof x === 'string'),
    );
    if (!files.has(binRel)) {
      violations.push(`${pkg.name}: package.json files missing "${binRel}"`);
    }
    if (!files.has('bin/bunfig.toml')) {
      violations.push(
        `${pkg.name}: package.json files missing "bin/bunfig.toml"`,
      );
    }
    for (const leaked of [`bin/${binName}`, `bin/${binName}.cmd`]) {
      if (files.has(leaked)) {
        violations.push(
          `${pkg.name}: package.json files must not publish raw wrapper "${leaked}"`,
        );
      }
    }
  }
  const spec = deriveLauncherSpec(pkg, binName);
  for (const expected of expectedLauncherFiles(spec)) {
    const abs = join(root, pkgDir, expected.relPath);
    if (!existsSync(abs)) {
      violations.push(`${pkgDir}: missing launcher file ${expected.relPath}`);
      continue;
    }
    const actual = readFileSync(abs, 'utf8').replaceAll('\r\n', '\n');
    if (actual !== expected.content) {
      violations.push(
        `${pkgDir}/${expected.relPath}: drifted from single-source launcher template (run bun scripts/generate-launchers.ts)`,
      );
    }
  }
}

function verifyBinEntry(opts: {
  root: string;
  pkg: WorkspacePackage;
  binName: string;
  binRel: string;
  version: string;
  hasI18n: boolean;
  hasUpdater: boolean;
  env: Record<string, string | undefined>;
  violations: string[];
}): void {
  const label = `${opts.pkg.name} (${opts.binName})`;
  checkLauncherConventions(
    opts.root,
    opts.pkg,
    opts.binName,
    opts.binRel,
    opts.violations,
  );
  const entryAbs = join(opts.root, opts.pkg.dir, opts.binRel);

  for (const vFlag of ['-V', '--version'] as const) {
    const res = runBin(entryAbs, [vFlag], opts.env);
    if (res.status !== 0 || res.stdout.trim() !== opts.version) {
      opts.violations.push(
        `${label} (${vFlag}): expected exit 0 & version "${opts.version}", got ${String(res.status)} & "${res.stdout.trim()}"`,
      );
    }
  }

  const helpOpts = {
    maxCols: 80,
    requireExitCodes: true,
    forbidWrappedLines: opts.binName.length <= 14,
  };
  const checkHelp = (args: readonly string[], forbidCjk = false) =>
    checkHelpOutput(
      label,
      entryAbs,
      args,
      opts.env,
      { ...helpOpts, forbidCjk },
      opts.violations,
    );
  const longHelp = checkHelp(['--help']);
  const shortHelp = checkHelp(['-h']);
  if (longHelp !== null && shortHelp !== null && longHelp !== shortHelp) {
    opts.violations.push(`${label}: --help output differs from -h`);
  }
  const localizedHelpCmds: Array<readonly string[]> = [
    ...(opts.hasI18n ? [[], ['lang']] : []),
    ...(opts.hasUpdater ? [['update'], ['uninstall']] : []),
  ];
  for (const prefix of localizedHelpCmds) {
    for (const loc of ['zh', 'en'] as const) {
      checkHelp([...prefix, '--help', '--lang', loc], loc === 'en');
    }
  }
  checkAgentJsonContract({
    ...opts,
    label,
    entryAbs,
    longHelp,
    runBin,
    buildIsolatedEnv,
    ansiRe: ANSI_RE,
    cjkRe: CJK_RE,
  });
}

export function lintCliContracts(root: string = REPO_ROOT): string[] {
  const violations: string[] = [];
  const packages = listWorkspacePackages(root);
  for (const pkg of packages) {
    if (pkg.manifest.private === true) continue;
    const repo = pkg.manifest.repository as { directory?: unknown } | undefined;
    if (repo?.directory !== pkg.dir) {
      violations.push(`${pkg.name}: repository.directory !== "${pkg.dir}"`);
    }
    const hp = pkg.manifest.homepage;
    if (typeof hp !== 'string' || !hp.includes(`/${pkg.dir}`)) {
      violations.push(`${pkg.name}: homepage must include "/${pkg.dir}"`);
    }
  }
  const cliPackages = packages.filter((p) => resolveBinEntries(p).length > 0);
  if (cliPackages.length === 0) return violations;

  const tmpHome = makeTmpRoot('lint-cli-contracts-');
  const env = buildIsolatedEnv(tmpHome);
  try {
    for (const pkg of cliPackages) {
      const version =
        typeof pkg.manifest.version === 'string' ? pkg.manifest.version : '';
      const deps = listDeclaredDeps(pkg);
      const hasI18n = deps.some(
        (d) => d === 'cli-i18n' || d.endsWith('/cli-i18n'),
      );
      const hasUpdater = deps.some(
        (d) => d === 'cli-updater' || d.endsWith('/cli-updater'),
      );
      for (const [binName, binRel] of resolveBinEntries(pkg)) {
        verifyBinEntry({
          root,
          pkg,
          binName,
          binRel,
          version,
          hasI18n,
          hasUpdater,
          env,
          violations,
        });
      }
    }

    // Also probe built native-binary Rust CLIs declared in tools.manifest.json (ADR 0042 §3.5)
    const manifest = tryLoadToolsManifest(root);
    const exeSuffix = process.platform === 'win32' ? '.exe' : '';
    for (const tool of manifest?.tools ?? []) {
      if (!isNativeBinaryTool(tool)) continue;
      const cargoPath = join(root, tool.cliDir, 'Cargo.toml');
      if (!existsSync(cargoPath)) continue;
      const exeCandidates = [
        join(root, 'target', 'release', `${tool.bin}${exeSuffix}`),
        join(root, 'target', 'debug', `${tool.bin}${exeSuffix}`),
      ];
      const exeAbs = exeCandidates.find((p) => existsSync(p));
      if (exeAbs === undefined) continue;
      const cargoText = readFileSync(cargoPath, 'utf8');
      const version = cargoText.match(/^version\s*=\s*"([^"]+)"/m)?.[1] ?? '';
      const label = `${tool.package} (${tool.bin}, native)`;
      for (const vFlag of ['-V', '--version'] as const) {
        const res = runNativeBin(exeAbs, [vFlag], env);
        if (res.status !== 0 || res.stdout.trim() !== version) {
          violations.push(
            `${label} (${vFlag}): expected exit 0 & version "${version}", got ${String(res.status)} & "${res.stdout.trim()}"`,
          );
        }
      }
      const helpOpts = {
        maxCols: 80,
        requireExitCodes: true,
        forbidWrappedLines: true,
        runner: runNativeBin,
      };
      const longHelp = checkHelpOutput(
        label,
        exeAbs,
        ['--help'],
        env,
        helpOpts,
        violations,
      );
      const shortHelp = checkHelpOutput(
        label,
        exeAbs,
        ['-h'],
        env,
        helpOpts,
        violations,
      );
      if (longHelp !== null && shortHelp !== null && longHelp !== shortHelp) {
        violations.push(`${label}: --help output differs from -h`);
      }
      for (const prefix of [[], ['lang']] as const) {
        for (const loc of ['zh', 'en'] as const) {
          checkHelpOutput(
            label,
            exeAbs,
            [...prefix, '--help', '--lang', loc],
            env,
            { ...helpOpts, forbidCjk: loc === 'en' },
            violations,
          );
        }
      }
      checkAgentJsonContract({
        label,
        binName: tool.bin,
        entryAbs: exeAbs,
        version,
        hasI18n: true,
        hasUpdater: false,
        longHelp,
        env,
        violations,
        runBin: runNativeBin,
        buildIsolatedEnv,
        ansiRe: ANSI_RE,
        cjkRe: CJK_RE,
      });
    }
  } finally {
    rmSync(tmpHome, { recursive: true, force: true });
  }

  return violations;
}

function main(): void {
  const violations = lintCliContracts();
  if (violations.length === 0) {
    process.stdout.write('仓库 CLI 契约一致性闸门全绿 ✓\n');
    return;
  }
  process.stderr.write(`检出 ${violations.length} 项 CLI 契约违规:\n`);
  for (const v of violations) {
    process.stderr.write(`  - ${v}\n`);
  }
  process.exitCode = 1;
}

if (import.meta.main) main();
