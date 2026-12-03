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
import { makeTmpRoot } from './lib/tmp-root.ts';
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
  return {
    ...process.env,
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

function checkHelpOutput(
  label: string,
  entryAbsPath: string,
  args: readonly string[],
  env: Record<string, string | undefined>,
  options: {
    maxCols?: number;
    requireExitCodes?: boolean;
    forbidCjk?: boolean;
  },
  violations: string[],
): string | null {
  const res = runBin(entryAbsPath, args, env);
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
    for (const line of res.stdout.split('\n')) {
      const normalized = home ? line.replaceAll(home, '~') : line;
      const w = displayWidth(normalized);
      if (w > options.maxCols) {
        violations.push(
          `${tag}: line width ${w} > ${options.maxCols}: ${line}`,
        );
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

function assertJsonStdout(ctx: {
  label: string;
  entryAbs: string;
  args: readonly string[];
  env: Record<string, string | undefined>;
  validate: (parsed: Record<string, unknown>) => boolean;
  expectedDesc: string;
  violations: string[];
}): void {
  const { label, entryAbs, args, env, validate, expectedDesc, violations } =
    ctx;
  const tag = `${label} (${args.join(' ')})`;
  const res = runBin(entryAbs, args, env);
  if (res.status !== 0 || res.stderr.trim() !== '') {
    violations.push(
      `${tag}: expected exit 0 & empty stderr, got exit ${String(res.status)} & stderr "${res.stderr.trim()}"`,
    );
    return;
  }
  try {
    const parsed = JSON.parse(res.stdout) as Record<string, unknown>;
    if (!validate(parsed)) {
      violations.push(
        `${tag}: expected ${expectedDesc}, got ${res.stdout.trim()}`,
      );
    }
  } catch {
    violations.push(`${tag}: stdout is not valid JSON: ${res.stdout.trim()}`);
  }
}

function assertJsonStderrError(ctx: {
  label: string;
  entryAbs: string;
  args: readonly string[];
  env: Record<string, string | undefined>;
  violations: string[];
  expectedCode?: string;
  forbidCjk?: boolean;
}): void {
  const { label, entryAbs, args, env, violations, expectedCode, forbidCjk } =
    ctx;
  const tag = `${label} (${args.join(' ')})`;
  const res = runBin(entryAbs, args, env);
  if (res.status === 0 || res.stdout.trim() !== '') {
    violations.push(
      `${tag}: expected non-zero exit & empty stdout, got exit ${String(res.status)}`,
    );
    return;
  }
  if (ANSI_RE.test(res.stderr)) {
    violations.push(`${tag}: leaked ANSI in stderr JSON`);
    return;
  }
  if (forbidCjk === true && CJK_RE.test(res.stderr)) {
    violations.push(`${tag}: leaked CJK characters in English JSON error`);
  }
  try {
    const parsed = JSON.parse(res.stderr) as {
      ok?: unknown;
      error?: { code?: unknown; message?: unknown };
    };
    const valid =
      parsed.ok === false &&
      typeof parsed.error?.code === 'string' &&
      parsed.error.code.trim() !== '' &&
      typeof parsed.error?.message === 'string' &&
      parsed.error.message.trim() !== '';
    if (!valid) {
      violations.push(
        `${tag}: expected { ok: false, error: { code, message } }, got ${res.stderr.trim()}`,
      );
      return;
    }
    if (expectedCode !== undefined && parsed.error?.code !== expectedCode) {
      violations.push(
        `${tag}: expected error.code "${expectedCode}", got "${String(parsed.error?.code)}"`,
      );
    }
  } catch {
    violations.push(`${tag}: stderr is not valid JSON: ${res.stderr.trim()}`);
  }
}

function checkAgentJsonContract(opts: {
  label: string;
  entryAbs: string;
  version: string;
  hasI18n: boolean;
  hasUpdater: boolean;
  longHelp: string | null;
  env: Record<string, string | undefined>;
  violations: string[];
}): void {
  const base = {
    label: opts.label,
    entryAbs: opts.entryAbs,
    env: opts.env,
    violations: opts.violations,
  };
  if (opts.longHelp !== null && !opts.longHelp.includes('--json')) {
    opts.violations.push(
      `${opts.label} (--help): missing --json option documentation`,
    );
  }
  assertJsonStdout({
    ...base,
    args: ['--version', '--json'],
    validate: (p) => p.ok === true && p.version === opts.version,
    expectedDesc: `{ ok: true, version: "${opts.version}" }`,
  });
  assertJsonStderrError({
    ...base,
    args: ['--unknown-contract-probe', '--json'],
    expectedCode: 'INVALID_ARGUMENT',
  });
  if (opts.hasI18n) {
    assertJsonStderrError({
      ...base,
      args: ['--unknown-contract-probe', '--lang', 'en', '--json'],
      expectedCode: 'INVALID_ARGUMENT',
      forbidCjk: true,
    });
    assertJsonStdout({
      ...base,
      args: ['lang', '--json'],
      validate: (p) =>
        p.ok === true && (p.locale === 'zh' || p.locale === 'en'),
      expectedDesc: '{ ok: true, locale }',
    });
  }
  if (opts.hasUpdater) {
    assertJsonStdout({
      ...base,
      args: ['uninstall', '--help', '--json'],
      validate: (p) =>
        p.ok === true && typeof p.help === 'string' && p.help.trim() !== '',
      expectedDesc: '{ ok: true, help }',
    });
    assertJsonStderrError({
      ...base,
      args: opts.hasI18n
        ? ['uninstall', '--lang', 'en', '--json']
        : ['uninstall', '--json'],
      forbidCjk: opts.hasI18n,
    });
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

  const helpOpts = { maxCols: 80, requireExitCodes: true };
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
  checkAgentJsonContract({ ...opts, label, entryAbs, longHelp });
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
