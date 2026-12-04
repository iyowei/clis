/**
 * 仓库 CLI 契约闸门 AI Agent `--json` 与多语言覆盖校验原语 (供 `scripts/lint-cli-contracts.ts` 复用)。
 */
import { join } from 'node:path';

export interface RunBinResult {
  status: number | null;
  stdout: string;
  stderr: string;
  error?: string;
}

export type RunBinFn = (
  entryAbsPath: string,
  args: readonly string[],
  env: Record<string, string | undefined>,
) => RunBinResult;

export interface AgentJsonContractOptions {
  label: string;
  binName: string;
  entryAbs: string;
  version: string;
  hasI18n: boolean;
  hasUpdater: boolean;
  longHelp: string | null;
  env: Record<string, string | undefined>;
  violations: string[];
  runBin: RunBinFn;
  buildIsolatedEnv: (home: string) => Record<string, string | undefined>;
  ansiRe: RegExp;
  cjkRe: RegExp;
}

function assertJsonStdout(ctx: {
  label: string;
  entryAbs: string;
  args: readonly string[];
  env: Record<string, string | undefined>;
  validate: (parsed: Record<string, unknown>) => boolean;
  expectedDesc: string;
  forbidCjk?: boolean;
  violations: string[];
  runBin: RunBinFn;
  cjkRe: RegExp;
}): void {
  const {
    label,
    entryAbs,
    args,
    env,
    validate,
    expectedDesc,
    forbidCjk,
    violations,
    runBin,
    cjkRe,
  } = ctx;
  const tag = `${label} (${args.join(' ')})`;
  const res = runBin(entryAbs, args, env);
  if (res.status !== 0 || res.stderr.trim() !== '') {
    violations.push(
      `${tag}: expected exit 0 & empty stderr, got exit ${String(res.status)} & stderr "${res.stderr.trim()}"`,
    );
    return;
  }
  if (forbidCjk === true && cjkRe.test(res.stdout)) {
    violations.push(`${tag}: leaked CJK characters in English JSON stdout`);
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
  runBin: RunBinFn;
  ansiRe: RegExp;
  cjkRe: RegExp;
}): void {
  const {
    label,
    entryAbs,
    args,
    env,
    violations,
    expectedCode,
    forbidCjk,
    runBin,
    ansiRe,
    cjkRe,
  } = ctx;
  const tag = `${label} (${args.join(' ')})`;
  const res = runBin(entryAbs, args, env);
  if (res.status === 0 || res.stdout.trim() !== '') {
    violations.push(
      `${tag}: expected non-zero exit & empty stdout, got exit ${String(res.status)}`,
    );
    return;
  }
  if (ansiRe.test(res.stderr)) {
    violations.push(`${tag}: leaked ANSI in stderr JSON`);
    return;
  }
  if (forbidCjk === true && cjkRe.test(res.stderr)) {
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

/** 校验单 CLI 的 AI Agent `--json` 输出、错误信封与前置 `--lang`/`CLIS_LANG` 覆盖契约 */
export function checkAgentJsonContract(opts: AgentJsonContractOptions): void {
  const base = {
    label: opts.label,
    entryAbs: opts.entryAbs,
    env: opts.env,
    violations: opts.violations,
    runBin: opts.runBin,
    ansiRe: opts.ansiRe,
    cjkRe: opts.cjkRe,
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
  assertJsonStderrError({
    ...base,
    args: ['--version', '--unknown-contract-probe', '--json'],
    expectedCode: 'INVALID_ARGUMENT',
  });
  if (opts.hasI18n) {
    assertJsonStderrError({
      ...base,
      args: ['--unknown-contract-probe', '--lang', 'en', '--json'],
      expectedCode: 'INVALID_ARGUMENT',
      forbidCjk: true,
    });
    for (const args of [
      ['lang', '--json'],
      ['--lang', 'en', '--json', 'lang'],
    ]) {
      assertJsonStdout({
        ...base,
        args,
        validate: (p) =>
          p.ok === true &&
          (args[0] === '--lang'
            ? p.locale === 'en'
            : p.locale === 'zh' || p.locale === 'en'),
        expectedDesc: '{ ok: true, locale }',
        forbidCjk: args[0] === '--lang',
      });
    }
    const probeEnv = opts.buildIsolatedEnv(
      join(opts.env.HOME!, 'lang-probe', opts.binName),
    );
    assertJsonStdout({
      ...base,
      env: { ...probeEnv, CLIS_LANG: 'en', CLIS_TEST_OS_LOCALE: 'en' },
      args: ['lang', 'zh', '--json'],
      validate: (p) =>
        p.ok === true &&
        p.updated === true &&
        p.savedPreference === 'zh' &&
        p.locale === 'en' &&
        p.source === 'suite-env',
      expectedDesc:
        '{ ok: true, updated: true, savedPreference: "zh", locale: "en", source: "suite-env" }',
      forbidCjk: true,
    });
    const flagRes = opts.runBin(opts.entryAbs, ['lang', 'zh', '--lang', 'en'], {
      ...probeEnv,
      CLIS_LANG: undefined,
      CLIS_TEST_OS_LOCALE: 'en',
    });
    if (flagRes.status !== 0 || opts.cjkRe.test(flagRes.stdout)) {
      opts.violations.push(
        `${opts.label} (lang zh --lang en): expected exit 0 & zero CJK`,
      );
    }
    assertJsonStderrError({
      ...base,
      args: [
        'lang',
        '--unknown-contract-probe',
        '--help',
        '--lang',
        'en',
        '--json',
      ],
      expectedCode: 'INVALID_ARGUMENT',
      forbidCjk: true,
    });
    assertJsonStderrError({
      ...base,
      args: ['lang', 'bogus-pos-probe', '--help', '--lang', 'en', '--json'],
      expectedCode: 'INVALID_ARGUMENT',
      forbidCjk: true,
    });
  }
  assertJsonStderrError({
    ...base,
    args: [
      '--json=false',
      '--version',
      ...(opts.hasI18n ? ['--lang', 'en'] : []),
      '--json',
    ],
    expectedCode: 'INVALID_ARGUMENT',
    forbidCjk: opts.hasI18n,
  });
  if (opts.hasUpdater) {
    assertJsonStderrError({
      ...base,
      args: [
        'update',
        '--unknown-contract-probe',
        '--version',
        ...(opts.hasI18n ? ['--lang', 'en'] : []),
        '--json',
      ],
      expectedCode: 'INVALID_ARGUMENT',
      forbidCjk: opts.hasI18n,
    });
    assertJsonStderrError({
      ...base,
      args: [
        '--version',
        'update',
        '--unknown-contract-probe',
        ...(opts.hasI18n ? ['--lang', 'en'] : []),
        '--json',
      ],
      expectedCode: 'INVALID_ARGUMENT',
      forbidCjk: opts.hasI18n,
    });
    assertJsonStderrError({
      ...base,
      args: [
        'update',
        '--pm',
        ...(opts.hasI18n ? ['--lang', 'en'] : []),
        '--json',
      ],
      expectedCode: 'INVALID_ARGUMENT',
      forbidCjk: opts.hasI18n,
    });
    assertJsonStderrError({
      ...base,
      args: [
        'update',
        '--pm',
        '--json',
        'bun',
        '--help',
        ...(opts.hasI18n ? ['--lang', 'en'] : []),
      ],
      expectedCode: 'INVALID_ARGUMENT',
      forbidCjk: opts.hasI18n,
    });
    const helpProbes: Array<readonly string[]> = [
      ['uninstall', '--help', '--json'],
      ...(opts.hasI18n
        ? [
            ['--lang', 'en', '--json', 'update', '--help'],
            ['--lang', 'en', '--json', 'uninstall', '--help'],
          ]
        : []),
    ];
    for (const args of helpProbes) {
      assertJsonStdout({
        ...base,
        args,
        validate: (p) =>
          p.ok === true && typeof p.help === 'string' && p.help.trim() !== '',
        expectedDesc: '{ ok: true, help }',
        forbidCjk: args[0] === '--lang',
      });
    }
    assertJsonStderrError({
      ...base,
      args: opts.hasI18n
        ? ['uninstall', '--lang', 'en', '--json']
        : ['uninstall', '--json'],
      forbidCjk: opts.hasI18n,
    });
  }
}
