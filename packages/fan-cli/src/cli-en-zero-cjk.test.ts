/**
 * `@iyowei/fan-cli` `--lang en` 与 `--lang en --json` 全路径零 CJK 守卫测试:
 * 覆盖 status / set / max / min / auto / boost / apply / persist (status/sync/uninstall) 与全部告警/错误通道。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  type FanDaemonIpc,
  FanError,
  type FanInfo,
  type FanStateStore,
  type FanTransport,
  type PersistDaemonStatus,
  createMacOsFanStateStore,
} from '@iyowei/fan';

import { type CliDeps, type PersistDaemonOps, runCli } from './cli.ts';

const CJK_RE = /[\u4e00-\u9fff]/;

const DUAL_FANS: FanInfo[] = [
  {
    index: 0,
    actualRpm: 2800,
    targetRpm: 2800,
    minRpm: 1350,
    maxRpm: 6250,
    mode: 'manual',
    percent: 29.6,
  },
  {
    index: 1,
    actualRpm: 2800,
    targetRpm: 2800,
    minRpm: 1350,
    maxRpm: 6750,
    mode: 'manual',
    percent: 26.9,
  },
];

function makeDualTransport(): FanTransport {
  return {
    readFans: () => DUAL_FANS.map((f) => ({ ...f })),
    applyWrites(reqs) {
      return DUAL_FANS.map((f) => {
        const r = reqs.find((item) => item.fanIndex === f.index);
        if (r === undefined) return { ...f };
        return r.kind === 'auto'
          ? { ...f, mode: 'auto', targetRpm: 0, actualRpm: 0, percent: 0 }
          : {
              ...f,
              mode: 'manual',
              targetRpm: r.targetRpm,
              actualRpm: r.targetRpm,
            };
      });
    },
    isMacsFanControlRunning: () => true,
  };
}

function makeStubStateStore(): FanStateStore {
  return { path: '/stub/state.json', read: () => null, write: () => {} };
}

function makeStubPersistOps(): PersistDaemonOps {
  const status: PersistDaemonStatus = {
    installed: true,
    running: true,
    label: 'com.iyowei.fan',
    plistPath: '/stub/com.iyowei.fan.plist',
    daemonScriptPath: '/stub/fan-helper',
    statePath: '/stub/state.json',
    logPath: '/stub/iyowei-fan.log',
    state: null,
  };
  return {
    getStatus: () => status,
    install: () => status,
    uninstall: () => status,
    ensure: () => ({ status, action: 'unchanged' }),
  };
}

const tempHomes: string[] = [];

afterEach(() => {
  for (const dir of tempHomes.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

async function runZeroCjk(
  home: string,
  argv: string[],
  extraDeps: CliDeps = {},
): Promise<{ code: number; out: string; err: string }> {
  const out: string[] = [];
  const err: string[] = [];
  const code = await runCli(argv, {
    transport: makeDualTransport(),
    stateStore: makeStubStateStore(),
    persistOps: makeStubPersistOps(),
    homedir: home,
    env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
    stdoutColor: false,
    stderrColor: false,
    liveSettle: false,
    out: (l) => out.push(l),
    err: (l) => err.push(l),
    ...extraDeps,
  });
  const outText = out.join('\n');
  const errText = err.join('\n');
  expect(outText, `CJK leaked to stdout for ${argv.join(' ')}`).not.toMatch(
    CJK_RE,
  );
  expect(errText, `CJK leaked to stderr for ${argv.join(' ')}`).not.toMatch(
    CJK_RE,
  );
  return { code, out: outText, err: errText };
}

describe('fan-cli --lang en 与 --lang en --json 正常与告警路径零 CJK', () => {
  test('status / set(限幅) / max / min / auto / boost / apply / persist 全量通道零中文', async () => {
    const home = mkdtempSync(join(tmpdir(), 'fan-cli-en-ok-'));
    tempHomes.push(home);
    const corruptPath = join(home, 'corrupt-state.json');
    writeFileSync(corruptPath, '{broken-json', 'utf8');
    const realCorruptStore = createMacOsFanStateStore({
      statePath: corruptPath,
      locale: 'en',
    });

    for (const jsonFlag of [[], ['--json']]) {
      const st = await runZeroCjk(
        home,
        ['status', '--lang', 'en', ...jsonFlag],
        {
          stateStore: realCorruptStore,
        },
      );
      expect(st.code).toBe(0);
      if (jsonFlag.length > 0) {
        const parsed = JSON.parse(st.out) as {
          warnings: Array<{ code: string; message: string }>;
        };
        expect(parsed.warnings.map((w) => w.code)).toEqual([
          'STATE_CORRUPT',
          'MACS_FAN_CONTROL_RUNNING',
        ]);
      }
    }

    for (const argv of [
      ['set', '6500', '--once', '--lang', 'en'],
      ['set', '6500', '--once', '--lang', 'en', '--json'],
      ['max', '--lang', 'en'],
      ['max', '--lang', 'en', '--json'],
      ['min', '--lang', 'en'],
      ['min', '--lang', 'en', '--json'],
      ['auto', '--lang', 'en'],
      ['auto', '--lang', 'en', '--json'],
      ['boost', '--lang', 'en'],
      ['boost', '--lang', 'en', '--json'],
      ['boost', '55', '--lang', 'en'],
      ['boost', '55', '--lang', 'en', '--json'],
      ['boost', '45', '63', '--lang', 'en'],
      ['boost', '50..70', '--lang', 'en', '--json'],
      ['boost', 'default', '--lang', 'en'],
      ['boost', 'default', '--lang', 'en', '--json'],
      ['apply', '--lang', 'en'],
      ['apply', '--lang', 'en', '--json'],
      ['persist', 'status', '--lang', 'en'],
      ['persist', 'status', '--lang', 'en', '--json'],
      ['persist', 'sync', '--lang', 'en'],
      ['persist', 'sync', '--lang', 'en', '--json'],
      ['persist', 'uninstall', '--lang', 'en'],
      ['persist', 'uninstall', '--lang', 'en', '--json'],
    ]) {
      const res = await runZeroCjk(home, argv);
      expect(res.code, res.err).toBe(0);
    }

    for (const jsonFlag of [[], ['--json']]) {
      const pst = await runZeroCjk(
        home,
        ['persist', 'status', '--lang', 'en', ...jsonFlag],
        {
          persistOps: undefined,
          stateStore: undefined,
          platform: 'linux',
          env: { CLIS_TEST_OS_LOCALE: 'zh-CN', FAN_STATE_PATH: corruptPath },
        },
      );
      expect(pst.code).toBe(0);
      expect(pst.out).toContain('invalid JSON');
    }
  });
});

describe('fan-cli --lang en 与 --lang en --json 错误与守护降级路径零 CJK', () => {
  test('转速错误、越界索引、非 darwin 平台、守护同步失败及 IPC 降级告警全部零中文', async () => {
    const home = mkdtempSync(join(tmpdir(), 'fan-cli-en-err-'));
    tempHomes.push(home);

    for (const baseArgs of [
      ['set', '50'],
      ['set', '500'],
      ['set', '99999'],
      ['set', '0rpm'],
      ['set', '+50'],
      ['set', '150%'],
      ['set', 'abc'],
      ['boost', '20'],
      ['boost', '60'],
      ['boost', '60', '62'],
      ['boost', '95'],
      ['boost', 'abc'],
      ['status', '--fan', '9'],
    ]) {
      for (const suffix of [
        ['--lang', 'en'],
        ['--lang', 'en', '--json'],
      ]) {
        const res = await runZeroCjk(home, [...baseArgs, ...suffix]);
        expect(res.code).toBe(1);
        if (suffix.includes('--json')) {
          const parsed = JSON.parse(res.err) as {
            ok: boolean;
            error: { code: string; message: string };
          };
          expect(parsed.ok).toBe(false);
        }
      }
    }

    for (const suffix of [
      ['--lang', 'en'],
      ['--lang', 'en', '--json'],
    ]) {
      const platRes = await runZeroCjk(home, ['status', ...suffix], {
        transport: undefined,
        persistOps: undefined,
        platform: 'linux',
      });
      expect(platRes.code).toBe(1);
      expect(platRes.err).toContain('current: linux');
    }

    const failingEnsureOps: PersistDaemonOps = {
      ...makeStubPersistOps(),
      ensure: () => {
        throw new FanError(
          'DAEMON_FAILED',
          'Bootstrap failed: 5: Input/output error',
        );
      },
    };
    for (const suffix of [
      ['--lang', 'en'],
      ['--lang', 'en', '--json'],
    ]) {
      const failRes = await runZeroCjk(home, ['max', ...suffix], {
        persistOps: failingEnsureOps,
      });
      expect(failRes.code).toBe(1);
      expect(failRes.err).toContain('code 5');
      if (suffix.includes('--json')) {
        const parsed = JSON.parse(failRes.err) as {
          error: { code: string; message: string; hint?: string };
        };
        expect(parsed.error.code).toBe('DAEMON_FAILED');
        expect(parsed.error.hint).toContain('fan persist sync');
      }
    }

    const okIpc: FanDaemonIpc = {
      socketPath: '/stub/fan.sock',
      ping: () => true,
      waitReady: () => true,
      mutate: () => ({
        fans: DUAL_FANS,
        persisted: null,
        didPersist: true,
      }),
    };
    for (const suffix of [
      ['--lang', 'en'],
      ['--lang', 'en', '--json'],
    ]) {
      const warnRes = await runZeroCjk(home, ['max', ...suffix], {
        persistOps: failingEnsureOps,
        daemonIpc: okIpc,
      });
      expect(warnRes.code).toBe(0);
      expect(warnRes.out).toContain('code 5');
    }

    // liveSettle 外部切回 auto 时 EXTERNAL_AUTO_OVERRIDE 告警与标题全英文零 CJK
    let reverted = false;
    const overrideTransport: FanTransport = {
      readFans: () => [
        {
          index: 0,
          actualRpm: reverted ? 1380 : 0,
          targetRpm: reverted ? 0 : 6250,
          minRpm: 1350,
          maxRpm: 6250,
          mode: reverted ? 'auto' : 'manual',
          percent: reverted ? 0.6 : 0,
        },
      ],
      applyWrites() {
        reverted = false;
        const snap = this.readFans();
        reverted = true;
        return snap;
      },
      isMacsFanControlRunning: () => false,
    };
    const chunks: string[] = [];
    const settleCode = await runCli(['max', '--once', '--lang', 'en'], {
      transport: overrideTransport,
      stateStore: makeStubStateStore(),
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
      stdoutColor: false,
      stderrColor: false,
      rawWrite: (c) => chunks.push(c),
      liveSettle: true,
      settleIntervalMs: 5,
      settleMaxMs: 200,
    });
    expect(settleCode).toBe(0);
    const finalFrame = chunks[chunks.length - 1]!;
    expect(finalFrame).toContain('Reverted to Auto Thermal');
    expect(finalFrame).toContain('Manual speed was reverted to auto');
    expect(finalFrame).not.toMatch(CJK_RE);
  });
});
