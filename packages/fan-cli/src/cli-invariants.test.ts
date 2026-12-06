/**
 * `@iyowei/fan-cli` 命令语法不变量矩阵测试与流式 EPIPE 退出回归守卫:
 * 用正交矩阵一次性兜底全部子命令的帮助对称性、版本透传、80 列宽、-- 边界、吃值旗标防吞与断管退出。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawn } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import { UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';
import {
  type FanInfo,
  type FanTransport,
  createFanController,
} from '@iyowei/fan';

import { parseArgs } from './args.ts';
import { runWatchLoop } from './cli-helpers.ts';
import { runCli } from './cli.ts';
import {
  ALL_SUBCOMMANDS,
  NATIVE_SUBCOMMANDS,
  type NativeOptionFlag,
  SUBCOMMAND_SPECS,
} from './command-spec.ts';
import { CATALOG_EN, CATALOG_ZH } from './help-catalog.ts';
import { resolveSubcommandCatalog } from './help-subcommands.ts';
import { displayWidth } from './help.ts';

const ANSI_CSI_RE = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*m`, 'g');
const stripAnsi = (text: string): string => text.replace(ANSI_CSI_RE, '');

const REQUIRED_VALUE_FLAGS = ['--fan', '--lang'] as const;
const NEXT_FLAGS = [
  '--help',
  '-h',
  '--lang',
  '--json',
  '-V',
  '--version',
  '--unknown',
] as const;

const tempDirs: string[] = [];

afterEach(() => {
  for (const d of tempDirs.splice(0)) {
    rmSync(d, { recursive: true, force: true });
  }
}, 20_000);

function createStubTransport(): FanTransport {
  const sample: FanInfo = {
    index: 0,
    actualRpm: 0,
    targetRpm: 0,
    minRpm: 1350,
    maxRpm: 6250,
    mode: 'auto',
    percent: 0,
  };
  return {
    readFans: () => [{ ...sample }],
    applyWrites: () => {
      throw new Error('unused');
    },
    isMacsFanControlRunning: () => false,
  };
}

async function runIsolated(argv: string[], color = false, sharedHome?: string) {
  const home = sharedHome ?? mkdtempSync(join(tmpdir(), 'fan-inv-'));
  if (sharedHome === undefined) tempDirs.push(home);
  const out: string[] = [];
  const err: string[] = [];
  const code = await runCli(argv, {
    homedir: home,
    env: {
      CLIS_TEST_OS_LOCALE: 'zh-CN',
      XDG_CONFIG_HOME: `${home}/very/deep/custom/xdg/config/directory`,
      USERPROFILE: home,
      APPDATA: join(home, 'AppData', 'Roaming'),
      LOCALAPPDATA: join(home, 'AppData', 'Local'),
    },
    transport: createStubTransport(),
    stdoutColor: color,
    stderrColor: color,
    out: (l) => out.push(l),
    err: (l) => err.push(l),
    version: '1.6.0',
  });
  return { code, out: out.join('\n'), err: err.join('\n') };
}

function collectDocumentedFlags(
  sub: keyof typeof SUBCOMMAND_SPECS,
  locale: 'zh' | 'en',
): Set<string> {
  const { cat } = resolveSubcommandCatalog(sub, locale);
  const docTokens = new Set<string>();
  for (const opt of [...cat.options, ...cat.metaOptions]) {
    for (const part of opt.flag.split(',')) {
      const tok = part.trim();
      if (tok.startsWith('-')) docTokens.add(tok);
    }
  }
  return docTokens;
}

describe('fan-cli 命令语法不变量矩阵', () => {
  test('防漂移: Command Spec、中英 helpCatalog、各自命令允许旗标与帮助文案双向 1:1 对齐', () => {
    const listedZh = new Set(
      CATALOG_ZH.subcommands.map((row) => row.name.split(' ')[0]!),
    );
    const listedEn = new Set(
      CATALOG_EN.subcommands.map((row) => row.name.split(' ')[0]!),
    );
    for (const sub of ALL_SUBCOMMANDS) {
      expect(listedZh.has(sub), `CATALOG_ZH 缺少 ${sub}`).toBe(true);
      expect(listedEn.has(sub), `CATALOG_EN 缺少 ${sub}`).toBe(true);
    }

    for (const locale of ['zh', 'en'] as const) {
      for (const sub of NATIVE_SUBCOMMANDS) {
        const key = sub as keyof typeof SUBCOMMAND_SPECS;
        const spec = SUBCOMMAND_SPECS[key];
        const docTokens = collectDocumentedFlags(key, locale);
        const expected = new Set(
          [...spec.allowedFlags].filter((f) => f !== '-V' && f !== '--version'),
        );
        expect(
          docTokens,
          `${sub}/${locale} 帮助选项与 Command Spec 不一致`,
        ).toEqual(expected);
      }
    }
  });

  test('全部 11 个子命令满足: 4 向帮助对称、80 列收口、1;34 蓝标题无 ANSI 退化与 -V/--json 透传', async () => {
    const sharedHome = mkdtempSync(join(tmpdir(), 'fan-inv-sym-'));
    tempDirs.push(sharedHome);
    for (const locale of ['zh', 'en'] as const) {
      for (const sub of ALL_SUBCOMMANDS) {
        const direct = await runIsolated(
          [sub, '--help', '--lang', locale],
          false,
          sharedHome,
        );
        const shortH = await runIsolated(
          [sub, '-h', '--lang', locale],
          false,
          sharedHome,
        );
        const prefix = await runIsolated(
          ['--help', sub, '--lang', locale],
          false,
          sharedHome,
        );
        const prefixShort = await runIsolated(
          ['-h', sub, '--lang', locale],
          false,
          sharedHome,
        );
        const colored = await runIsolated(
          [sub, '--help', '--lang', locale],
          true,
          sharedHome,
        );
        expect(direct.code, `${sub}/${locale} direct help`).toBe(0);
        expect(shortH.code, `${sub}/${locale} -h help`).toBe(0);
        expect(prefix.code, `${sub}/${locale} prefix help`).toBe(0);
        expect(prefixShort.code, `${sub}/${locale} -h prefix help`).toBe(0);
        expect(shortH.out).toBe(direct.out);
        expect(prefix.out).toBe(direct.out);
        expect(prefixShort.out).toBe(direct.out);
        expect(stripAnsi(colored.out)).toBe(direct.out);
        expect(colored.out).toContain('\u001b[1;34m');
        expect(direct.out).toContain(locale === 'zh' ? '退出码' : 'Exit Codes');
        expect(direct.out).toContain(
          locale === 'zh' ? '文档与源码' : 'Docs & Source',
        );
        for (const line of direct.out.split('\n')) {
          expect(
            displayWidth(line),
            `${sub}/${locale} 超 80 列: ${line}`,
          ).toBeLessThanOrEqual(80);
        }
      }
    }

    for (const sub of ALL_SUBCOMMANDS) {
      for (const vFlag of ['-V', '--version'] as const) {
        const plain = await runIsolated([sub, vFlag]);
        expect(plain.code, `${sub} ${vFlag}`).toBe(0);
        expect(plain.out.trim()).toBe('1.6.0');
        const json = await runIsolated([sub, vFlag, '--json']);
        expect(json.code, `${sub} ${vFlag} --json`).toBe(0);
        expect(JSON.parse(json.out)).toEqual({ ok: true, version: '1.6.0' });
      }
    }
  });
});

describe('fan-cli 边缘参数组合不变量矩阵', () => {
  test('吃值旗标 (--fan / --lang / update --pm / -w) 正交组合均不静默误吞为值', async () => {
    for (const vFlag of REQUIRED_VALUE_FLAGS) {
      for (const nextFlag of NEXT_FLAGS) {
        const res = await runIsolated(['set', vFlag, nextFlag, '--lang', 'en']);
        expect(res.code, `set ${vFlag} ${nextFlag}`).toBe(1);
        expect(res.err).not.toContain('Invalid fan index: --');
        expect(res.err).not.toContain('无效的风扇编号: --');

        const eqRes = await runIsolated(['set', `${vFlag}=`, '--lang', 'en']);
        expect(eqRes.code, `set ${vFlag}=`).toBe(1);
      }
    }

    for (const vFlag of UPDATE_VALUE_FLAGS) {
      for (const nextFlag of NEXT_FLAGS) {
        const res = await runIsolated([
          'update',
          vFlag,
          nextFlag,
          '--lang',
          'en',
        ]);
        expect(res.code, `update ${vFlag} ${nextFlag}`).toBe(1);
        expect(res.out).not.toBe('1.6.0');
      }
      const eqRes = await runIsolated(['update', `${vFlag}=`, '--lang', 'en']);
      expect(eqRes.code, `update ${vFlag}=`).toBe(1);
    }

    for (const nextFlag of NEXT_FLAGS) {
      const langRes = await runIsolated(['lang', '--lang', nextFlag, '--json']);
      expect(langRes.code, `lang --lang ${nextFlag}`).toBe(1);
      expect(langRes.out).not.toBe('1.6.0');
    }

    for (const helpFlag of ['-h', '--help'] as const) {
      const res = await runIsolated(['status', '-w', helpFlag, '--lang', 'en']);
      expect(res.code, `status -w ${helpFlag}`).toBe(0);
      expect(res.out).toContain('fan status');
    }

    for (const badFlag of ['--lang', '--unknown'] as const) {
      const res = await runIsolated(['status', '-w', badFlag, '--lang', 'en']);
      expect(res.code, `status -w ${badFlag}`).toBe(1);
      expect(res.err).not.toContain('Invalid watch interval');
    }

    for (const badWatch of [
      '--watch=',
      '-w abc',
      '-w -1',
      '-w 0.05',
      '-w 3601',
    ]) {
      const res = await runIsolated([
        'status',
        ...badWatch.split(' '),
        '--json',
      ]);
      expect(res.code, `status ${badWatch} --json`).toBe(1);
      expect(JSON.parse(res.err)).toMatchObject({ ok: false, error: {} });
    }

    const watchJson = parseArgs(['status', '-w', '--json'], 'en');
    expect(watchJson.ok).toBe(true);
    if (watchJson.ok) {
      expect(watchJson.options.watchSeconds).toBe(1);
      expect(watchJson.options.json).toBe(true);
    }
  });

  test('全笛卡尔积矩阵: 原生子命令 × 全量动作旗标严格遵循 Command Spec 且错误统一退 1', async () => {
    const flagProbes: ReadonlyArray<readonly [NativeOptionFlag, string[]]> = [
      ['--fan', ['--fan', '0']],
      ['--fixed', ['--fixed']],
      ['--once', ['--once']],
      ['--no-save', ['--no-save']],
      ['-w', ['-w', '1']],
      ['--watch', ['--watch=1']],
    ];
    for (const sub of NATIVE_SUBCOMMANDS) {
      const spec = SUBCOMMAND_SPECS[sub as keyof typeof SUBCOMMAND_SPECS];
      for (const [flagName, flagArgs] of flagProbes) {
        const argv =
          sub === 'set' ? [sub, '50%', ...flagArgs] : [sub, ...flagArgs];
        const allowed = spec.allowedFlags.has(flagName);
        const parsed = parseArgs(argv, 'en');
        expect(parsed.ok, `${argv.join(' ')} allowed=${allowed}`).toBe(allowed);
        if (!allowed) {
          const json = await runIsolated([...argv, '--lang', 'en', '--json']);
          expect(json.code, `${argv.join(' ')} --json`).toBe(1);
          expect(JSON.parse(json.err)).toMatchObject({
            ok: false,
            error: { code: 'INVALID_ARGUMENT', message: expect.any(String) },
          });
        }
      }
    }

    const badSpeeds: string[][] = [
      ['set', '50%%'],
      ['set', '-10'],
      ['set', '3000.5'],
      ['boost', '20'],
      ['boost', '-5'],
      ['boost', '60', '62'],
      ['boost', '95'],
      ['persist', 'unknown-action'],
    ];
    for (const argv of badSpeeds) {
      const plain = await runIsolated([...argv, '--lang', 'en']);
      expect(plain.code, `${argv.join(' ')} plain`).toBe(1);
      expect(plain.err.length).toBeGreaterThan(0);

      const json = await runIsolated([...argv, '--lang', 'en', '--json']);
      expect(json.code, `${argv.join(' ')} --json`).toBe(1);
      expect(JSON.parse(json.err)).toMatchObject({
        ok: false,
        error: { code: expect.any(String), message: expect.any(String) },
      });
    }
  });

  test('位于 -- 之后的选项在所有子命令 (含 boost/lang/update) 均失去选项效力', async () => {
    for (const sub of [
      'status',
      'set',
      'boost',
      'persist',
      'lang',
      'update',
    ] as const) {
      for (const postFlag of [
        '--json',
        '--help',
        '-h',
        '--version',
        '-V',
        '--unknown',
      ] as const) {
        const res = await runIsolated(['--lang', 'en', sub, '--', postFlag]);
        expect(res.code, `${sub} -- ${postFlag}`).toBe(1);
        expect(res.out.trim()).toBe('');
        expect(res.err.trim().startsWith('{')).toBe(false);
      }
    }
  });
});

describe('fan-cli 流式 watch 断管退出回归守卫', () => {
  test('runWatchLoop 遇到同步或异步 EPIPE 时立即停止轮询且以退出码 0 安静结束', async () => {
    let ticks = 0;
    const code = await runWatchLoop({
      controller: createFanController({
        transport: createStubTransport(),
        platform: 'darwin',
      }),
      fanIndex: undefined,
      intervalSec: 0.1,
      color: false,
      json: true,
      locale: 'en',
      watchStdoutPipe: false,
      out: () => {
        ticks += 1;
        if (ticks >= 2) {
          const err = new Error('broken pipe') as Error & { code: string };
          err.code = 'EPIPE';
          throw err;
        }
      },
    });
    expect(code).toBe(0);
    expect(ticks).toBe(2);
  });

  test('真实子进程管道下游读完首行关闭后 runWatchLoop 零报错迅速退出 0 (防 EPIPE 挂死)', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'fan-epipe-'));
    tempDirs.push(dir);
    const scriptPath = join(dir, 'watch-pipe.ts');
    const helpersPath = resolve(import.meta.dir, 'cli-helpers.ts');
    writeFileSync(
      scriptPath,
      [
        `import { runWatchLoop } from ${JSON.stringify(helpersPath)};`,
        'const sample = { index: 0, actualRpm: 1350, targetRpm: 1350, minRpm: 1350, maxRpm: 6250, mode: "auto", percent: 0 };',
        'const controller = { status: () => ({ fans: [sample], macsFanControlRunning: false, warnings: [] }), set() { throw new Error("unused"); }, max() { throw new Error("unused"); }, min() { throw new Error("unused"); }, auto() { throw new Error("unused"); }, apply() { throw new Error("unused"); }, setBoostTemp() { throw new Error("unused"); } };',
        'const code = await runWatchLoop({ controller, fanIndex: undefined, intervalSec: 0.1, color: false, json: true, locale: "en", out: (line) => { process.stdout.write(`${line}\\n`); } });',
        'process.exit(code);',
      ].join('\n'),
      'utf8',
    );

    const result = await new Promise<{
      code: number | null;
      signal: NodeJS.Signals | null;
      stderr: string;
      firstLine: string;
    }>((resolveDone, rejectDone) => {
      const child = spawn(process.execPath, [scriptPath], {
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      let stdout = '';
      let stderr = '';
      let closedPipe = false;
      const timer = setTimeout(() => {
        child.kill('SIGKILL');
        rejectDone(new Error(`watch child hung on EPIPE; stderr=${stderr}`));
      }, 15_000);

      child.stderr.on('data', (chunk) => {
        stderr += String(chunk);
      });
      child.stdout.on('data', (chunk) => {
        stdout += String(chunk);
        if (!closedPipe && stdout.includes('\n')) {
          closedPipe = true;
          child.stdout.destroy();
        }
      });
      child.on('error', (err) => {
        clearTimeout(timer);
        rejectDone(err);
      });
      child.on('close', (code, signal) => {
        clearTimeout(timer);
        resolveDone({
          code,
          signal,
          stderr,
          firstLine: stdout.split('\n')[0] ?? '',
        });
      });
    });

    expect(result.firstLine.startsWith('{')).toBe(true);
    expect(result.stderr).toBe('');
    expect(result.signal).toBeNull();
    expect(result.code).toBe(0);
  }, 20_000);
});
