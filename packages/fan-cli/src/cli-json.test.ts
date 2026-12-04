/**
 * `cli.ts` (`runCli`) JSON 统一输出与英文错误全本地化测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import type {
  FanInfo,
  FanStateStore,
  FanTransport,
  PersistDaemonStatus,
} from '@iyowei/fan';

import { type PersistDaemonOps, runCli } from './cli.ts';

function makeStubTransport(): FanTransport {
  const fans: FanInfo[] = [
    {
      index: 0,
      actualRpm: 0,
      targetRpm: 0,
      minRpm: 1350,
      maxRpm: 6250,
      mode: 'auto',
      percent: 0,
    },
  ];
  return {
    readFans: () => fans.map((f) => ({ ...f })),
    applyWrites: () => fans.map((f) => ({ ...f })),
    isMacsFanControlRunning: () => false,
  };
}

function makeStubStateStore(): FanStateStore {
  return {
    path: '/stub/state.json',
    read: () => null,
    write: () => {},
  };
}

function makeStubPersistOps(): PersistDaemonOps {
  const status: PersistDaemonStatus = {
    installed: true,
    running: true,
    label: 'com.iyowei.fan',
    plistPath: '/stub/com.iyowei.fan.plist',
    daemonScriptPath: '/stub/fan-daemon.py',
    statePath: '/stub/state.json',
    logPath: '/stub/iyowei-fan.log',
    state: null,
  };
  return {
    getStatus: () => status,
    install: () => status,
    uninstall: () => status,
  };
}

const tempHomes: string[] = [];

afterEach(() => {
  for (const dir of tempHomes.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe('runCli JSON 错误与 --lang en 全量本地化', () => {
  test('--json 报错输出、lang --json、update --json 与 --lang en 全量报错英文隔离', async () => {
    const home = mkdtempSync(join(tmpdir(), 'fan-cli-json-'));
    tempHomes.push(home);
    const transport = makeStubTransport();
    const run = async (argv: string[]) => {
      const out: string[] = [];
      const err: string[] = [];
      const code = await runCli(argv, {
        transport,
        stateStore: makeStubStateStore(),
        persistOps: makeStubPersistOps(),
        homedir: home,
        env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
        stdoutColor: false,
        stderrColor: false,
        out: (l) => out.push(l),
        err: (l) => err.push(l),
        version: '1.6.0',
      });
      return { code, out: out.join('\n'), err: err.join('\n') };
    };

    const badArgJson = await run(['set', '--json']);
    expect(badArgJson.code).toBe(1);
    expect(JSON.parse(badArgJson.err)).toMatchObject({
      ok: false,
      error: { code: 'INVALID_ARGUMENT' },
    });

    const badSpeedJson = await run(['set', '50', '--json']);
    expect(badSpeedJson.code).toBe(1);
    const parsedSpeedErr = JSON.parse(badSpeedJson.err) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(parsedSpeedErr.ok).toBe(false);
    expect(parsedSpeedErr.error.code).toBe('INVALID_SPEED');
    expect(parsedSpeedErr.error.message).toContain('50%');

    for (const argv of [
      ['set', '150%', '--lang', 'en'],
      ['set', '0rpm', '--lang', 'en'],
      ['set', 'abc', '--lang', 'en'],
      ['set', '50', '--lang', 'en'],
    ]) {
      const res = await run(argv);
      expect(res.code).toBe(1);
      expect(res.err).not.toMatch(/[\u4e00-\u9fff]/);
    }

    const langQuery = await run(['--lang', 'en', 'lang', '--json']);
    expect(langQuery.code, langQuery.err).toBe(0);
    expect(JSON.parse(langQuery.out)).toMatchObject({
      ok: true,
      tool: 'fan',
      locale: 'en',
    });

    const langBadJson = await run(['lang', 'jp', '--json']);
    expect(langBadJson.code).toBe(1);
    expect(JSON.parse(langBadJson.err)).toMatchObject({
      ok: false,
      error: { code: 'INVALID_ARGUMENT' },
    });

    const updBadJson = await run([
      '--lang',
      'en',
      'update',
      '--pm',
      'bad',
      '--json',
    ]);
    expect(updBadJson.code).toBe(1);
    const updErrParsed = JSON.parse(updBadJson.err) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(updErrParsed.ok).toBe(false);
    expect(updErrParsed.error.message).toContain('fan update --help');

    // 区分 fan --help (全局) 与 fan status --help (子命令), 以及 set +50 / lang bad / lang save + --lang 覆盖
    const rootHelp = await run(['--help', '--lang', 'en']);
    const statusHelp = await run(['status', '--help', '--lang', 'en']);
    const langHelp = await run(['lang', '--help', '--lang', 'en']);
    expect(rootHelp.code).toBe(0);
    expect(statusHelp.code).toBe(0);
    expect(langHelp.code).toBe(0);
    expect(langHelp.out).toContain('--json');
    expect(statusHelp.out).toContain('FAN STATUS');
    expect(rootHelp.out).not.toContain('FAN STATUS');

    const relErr = await run(['set', '+50', '--lang', 'en']);
    expect(relErr.code).toBe(1);
    expect(relErr.err).toContain('is not supported');

    const langBadUsage = await run(['lang', 'bad', '--lang', 'en']);
    expect(langBadUsage.code).toBe(1);
    expect(langBadUsage.err).toContain('fan lang --help');

    const zhBadUnknown = await run(['--unknown']);
    expect(zhBadUnknown.code).toBe(1);
    expect(zhBadUnknown.err).toContain('fan --help');

    const langSaveWithOverride = await run([
      'lang',
      'en',
      '--lang',
      'zh',
      '--json',
    ]);
    expect(langSaveWithOverride.code, langSaveWithOverride.err).toBe(0);
    expect(JSON.parse(langSaveWithOverride.out)).toMatchObject({
      ok: true,
      updated: true,
      savedPreference: 'en',
      preference: 'zh',
      source: 'flag',
    });

    // lang / update 一致性: --version 透传, -- 终止符, --unknown 与 --lang fr 统一报错包装
    for (const argv of [
      ['lang', '--version'],
      ['update', '-V'],
    ]) {
      const verRes = await run(argv);
      expect(verRes.code).toBe(0);
      expect(verRes.out.trim()).toBe('1.6.0');
    }
    const langDashVersion = await run([
      '--lang',
      'en',
      'lang',
      '--',
      '--version',
    ]);
    expect(langDashVersion.code).toBe(1);
    expect(langDashVersion.err).toContain('Unsupported language');

    const langDashSave = await run(['lang', '--json', '--', 'en']);
    expect(langDashSave.code).toBe(0);
    expect(JSON.parse(langDashSave.out)).toMatchObject({
      ok: true,
      savedPreference: 'en',
    });

    const langUnknownOpt = await run(['lang', '--unknown', '--lang', 'en']);
    expect(langUnknownOpt.code).toBe(1);
    expect(langUnknownOpt.err).toContain('Unknown option: --unknown');
    expect(langUnknownOpt.err).toContain('fan lang --help');

    const langBadFlagVal = await run(['lang', '--lang', 'fr']);
    expect(langBadFlagVal.code).toBe(1);
    expect(langBadFlagVal.err).toContain('fan lang --help');

    const langHelpEn = await run(['lang', '--help', '--lang', 'en']);
    expect(langHelpEn.out).toContain('--lang <lang>');
    expect(langHelpEn.out).toContain('-h, --help');
    expect(langHelpEn.out).toContain('> OS');

    // --help <subcommand> 与 -- <subcommand> 对称支持 lang / update
    const prefixHelpLang = await run(['--help', 'lang', '--lang', 'en']);
    const prefixHelpUpdate = await run(['--help', 'update', '--lang', 'en']);
    expect(prefixHelpLang.code).toBe(0);
    expect(prefixHelpLang.out).toContain('FAN LANG');
    expect(prefixHelpLang.out).toContain('Exit Codes');
    expect(prefixHelpLang.out).toContain('Docs & Source');
    expect(prefixHelpUpdate.code).toBe(0);
    expect(prefixHelpUpdate.out).toContain('FAN UPDATE');
    expect(prefixHelpUpdate.out).toContain('Exit Codes');
    expect(prefixHelpUpdate.out).toContain('Docs & Source');

    const rootDashLang = await run(['--json', '--', 'lang', 'en']);
    expect(rootDashLang.code).toBe(0);
    expect(JSON.parse(rootDashLang.out)).toMatchObject({
      ok: true,
      savedPreference: 'en',
    });

    const dashJsonPos = await run(['--lang', 'en', 'status', '--', '--json']);
    expect(dashJsonPos.code).toBe(1);
    expect(dashJsonPos.err).toContain('Unexpected argument: --json');
    expect(dashJsonPos.err.trim().startsWith('{')).toBe(false);

    const rootDashSetErr = await run(['--lang', 'en', '--', 'set']);
    expect(rootDashSetErr.code).toBe(1);
    expect(rootDashSetErr.err).toContain('fan set --help');

    const updateDashCheck = await run([
      '--lang',
      'en',
      'update',
      '--',
      '--check',
    ]);
    expect(updateDashCheck.code).toBe(1);
    expect(updateDashCheck.err).toContain('Unexpected argument: --check');

    const fanMissingWithZh = await run(['set', '--fan', '--lang', 'zh']);
    expect(fanMissingWithZh.code).toBe(1);
    expect(fanMissingWithZh.err).toContain('参数 --fan 缺少风扇编号');
    expect(fanMissingWithZh.err).toContain('fan set --help');
  });
});

describe('R4-B08 后置 --lang en 守护链路零中文回归', () => {
  test('中文 OS 下 fan update --lang en --json 守护同步告警零中文泄漏', async () => {
    const home = mkdtempSync(join(tmpdir(), 'fan-cli-r4-'));
    tempHomes.push(home);
    const out: string[] = [];
    const err: string[] = [];
    const code = await runCli(['update', '--lang', 'en', '--json'], {
      platform: 'darwin',
      env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
      homedir: home,
      out: (l) => out.push(l),
      err: (l) => err.push(l),
      runSelfUpdateFn: async ({ io }) => {
        io?.out(JSON.stringify({ ok: true, updated: true }));
        return 0;
      },
      persistOps: {
        getStatus: () => ({
          installed: true,
          running: true,
          label: 'com.iyowei.fan',
          plistPath: '/tmp/a.plist',
          daemonScriptPath: '/tmp/fan-helper',
          statePath: '/tmp/state.json',
          socketPath: '/tmp/fan.sock',
          logPath: '/tmp/fan.log',
          state: null,
          helperVersion: '1.0.0',
          needsUpdate: true,
        }),
        install: () => {
          throw new Error('sync denied');
        },
        uninstall: () => {
          throw new Error('uninstall denied');
        },
        ensure: () => {
          throw new Error('sync denied');
        },
      },
    });
    expect(code).toBe(0);
    expect(out.join('\n')).not.toMatch(/[\u4e00-\u9fff]/);
    expect(err.join('\n')).not.toMatch(/[\u4e00-\u9fff]/);
  });
});
