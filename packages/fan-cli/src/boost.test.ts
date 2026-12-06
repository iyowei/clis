/**
 * `fan boost` 子命令、积极散热默认 `45°C -> 63°C` 双阈值线性曲线与 `actualRpm > 0` 进度条至少亮 1 格回归测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import type {
  FanInfo,
  FanPersistedState,
  FanStateStore,
  FanStatusReport,
  FanTransport,
  PersistDaemonStatus,
} from '@iyowei/fan';

import { type PersistDaemonOps, runCli } from './cli.ts';
import {
  displayWidth,
  renderBoostStatus,
  renderPersistStatus,
  renderReport,
  renderWatchLine,
} from './render.ts';

const ANSI_CSI_RE = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*m`, 'g');
const stripAnsi = (text: string): string => text.replace(ANSI_CSI_RE, '');

const tempHomes: string[] = [];

afterEach(() => {
  for (const dir of tempHomes.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function makeIsolatedHome(): string {
  const dir = mkdtempSync(join(tmpdir(), 'fan-boost-cli-'));
  tempHomes.push(dir);
  return dir;
}

describe('进度条 actualRpm > 0 至少亮 1 格规则', () => {
  test('1.2% (1411 RPM) 与 0.0% (1350 RPM) 起转态亮 1 格, 0 RPM 静止态保持 0 格', () => {
    const report: FanStatusReport = {
      hotspotTempC: 83.7,
      fans: [
        {
          index: 0,
          actualRpm: 1411,
          targetRpm: 1411,
          minRpm: 1350,
          maxRpm: 6250,
          mode: 'auto',
          percent: 1.2,
        },
        {
          index: 1,
          actualRpm: 1350,
          targetRpm: 1350,
          minRpm: 1350,
          maxRpm: 6750,
          mode: 'manual',
          percent: 0,
        },
        {
          index: 2,
          actualRpm: 0,
          targetRpm: 0,
          minRpm: 1350,
          maxRpm: 6250,
          mode: 'auto',
          percent: 0,
        },
      ],
      macsFanControlRunning: false,
      warnings: [],
    };
    const plain = renderReport(report, {
      color: false,
      json: false,
      locale: 'zh',
    });
    const colored = renderReport(report, {
      color: true,
      json: false,
      locale: 'zh',
    });
    expect(stripAnsi(colored)).toBe(plain);

    const fanLines = plain.split('\n').filter((l) => l.startsWith('  Fan '));
    expect(fanLines).toHaveLength(3);
    expect(fanLines[0]).toContain('◼▪▪▪▪▪▪▪▪▪▪▪');
    expect(fanLines[1]).toContain('◼▪▪▪▪▪▪▪▪▪▪▪');
    expect(fanLines[2]).toContain('▪▪▪▪▪▪▪▪▪▪▪▪');
    expect(fanLines[2]).not.toContain('◼');
    for (const line of fanLines) {
      expect(displayWidth(line)).toBe(66);
    }

    const watch = renderWatchLine(report, '02:30:00', false, 'zh');
    expect(watch).toContain('F0 1411 RPM ◼▪▪▪▪▪▪▪');
    expect(watch).toContain('F1 1350 RPM ◼▪▪▪▪▪▪▪');
    expect(watch).toContain('F2    0 RPM ▪▪▪▪▪▪▪▪');
  });
});

describe('fan boost 渲染面板与状态视图', () => {
  test('renderBoostStatus 与 renderPersistStatus 中英文对齐、去色等价且英文零 CJK', () => {
    const baseReport: FanStatusReport = {
      hotspotTempC: 58.4,
      fans: [
        {
          index: 0,
          actualRpm: 2200,
          targetRpm: 2200,
          minRpm: 1350,
          maxRpm: 6250,
          mode: 'manual',
          percent: 17.3,
        },
      ],
      macsFanControlRunning: false,
      warnings: [],
      persisted: {
        version: 1,
        updatedAt: '2026-12-06T00:00:00.000Z',
        boostTempC: 55,
        fans: { '0': { mode: 'auto' } },
      },
    };
    const zhPlain = renderBoostStatus(baseReport, {
      color: false,
      json: false,
      locale: 'zh',
    });
    const zhColor = renderBoostStatus(baseReport, {
      color: true,
      json: false,
      locale: 'zh',
    });
    expect(stripAnsi(zhColor)).toBe(zhPlain);
    expect(zhPlain).toContain('当前温区   55°C -> 63°C (自定义)');
    expect(zhPlain).toContain('55°C 起线性提速 -> 63°C 满速');
    expect(zhPlain).toContain('起始温度 30–85°C · 满速温度 35–95°C');
    expect(zhPlain).toContain('auto <= 52°C 释放回自动');

    const enPlain = renderBoostStatus(baseReport, {
      color: false,
      json: false,
      locale: 'en',
    });
    const enColor = renderBoostStatus(baseReport, {
      color: true,
      json: false,
      locale: 'en',
    });
    expect(stripAnsi(enColor)).toBe(enPlain);
    expect(enPlain).not.toMatch(/[\u4e00-\u9fff]/);
    expect(enPlain).toContain('Active Range   55°C..63°C (custom)');
    expect(enPlain).toContain('Linear 55°C..63°C -> max');
    expect(enPlain).toContain('Start temp 30–85°C · Full-speed temp 35–95°C');

    const jsonOut = JSON.parse(
      renderBoostStatus(baseReport, { color: false, json: true }),
    ) as Record<string, unknown>;
    expect(jsonOut.boostTempC).toBe(55);
    expect(jsonOut.defaultBoostTempC).toBe(45);
    expect(jsonOut.fullTempC).toBe(63);
    expect(jsonOut.defaultFullTempC).toBe(63);
    expect(jsonOut.minFullTempC).toBe(35);
    expect(jsonOut.maxFullTempC).toBe(95);
    expect(jsonOut.minSpanC).toBe(5);
    expect(jsonOut.isDefault).toBe(false);
    expect(jsonOut.autoReleaseTempC).toBe(52);

    const persistStatus: PersistDaemonStatus = {
      installed: true,
      running: true,
      label: 'com.iyowei.fan',
      plistPath: '/stub/com.iyowei.fan.plist',
      daemonScriptPath: '/stub/fan-helper',
      statePath: '/stub/state.json',
      logPath: '/stub/fan.log',
      state: baseReport.persisted!,
    };
    expect(
      renderPersistStatus(persistStatus, {
        color: false,
        json: false,
        locale: 'zh',
      }),
    ).toContain('55°C -> 63°C (自定义)');
    const persistEn = renderPersistStatus(persistStatus, {
      color: false,
      json: false,
      locale: 'en',
    });
    expect(persistEn).toContain('55°C..63°C (custom)');
    expect(persistEn).not.toMatch(/[\u4e00-\u9fff]/);

    // 混配 auto + --fixed 预设时 status 与 didPersist 页脚必须体现积极散热阈值, 不得误报纯固定转速
    const mixedReport: FanStatusReport = {
      hotspotTempC: 50.0,
      fans: [
        {
          index: 0,
          actualRpm: 1800,
          targetRpm: 1800,
          minRpm: 1350,
          maxRpm: 6250,
          mode: 'manual',
          percent: 9.2,
        },
        {
          index: 1,
          actualRpm: 3000,
          targetRpm: 3000,
          minRpm: 1350,
          maxRpm: 6750,
          mode: 'manual',
          percent: 30.6,
        },
      ],
      macsFanControlRunning: false,
      warnings: [],
      didPersist: true,
      persisted: {
        version: 1,
        updatedAt: '2026-12-06T00:00:00.000Z',
        boostTempC: 55,
        fans: {
          '0': { mode: 'auto' },
          '1': { mode: 'manual', kind: 'rpm', value: 3000, strategy: 'fixed' },
        },
      },
    };
    const mixedMutateZh = renderReport(mixedReport, {
      color: false,
      json: false,
      locale: 'zh',
    });
    expect(mixedMutateZh).toContain('混合策略');
    expect(mixedMutateZh).toContain('55°C->63°C');
    const mixedStatusZh = renderReport(
      { ...mixedReport, didPersist: undefined },
      { color: false, json: false, locale: 'zh' },
    );
    expect(mixedStatusZh).toContain('55°C->63°C 积极散热');
    expect(mixedStatusZh).not.toContain('· 固定转速');
    const mixedStatusEn = renderReport(
      { ...mixedReport, didPersist: undefined },
      { color: false, json: false, locale: 'en' },
    );
    expect(mixedStatusEn).toContain('Boost 55°C..63°C');
    expect(mixedStatusEn).not.toMatch(/[\u4e00-\u9fff]/);
  });
});

describe('fan boost 子命令与高温 auto 协同', () => {
  test('runCli 完整覆盖 fan boost 查看/修改/重置/越界报错与高温 auto 即时加速', async () => {
    let liveTemp = 83.7;
    const fans: FanInfo[] = [
      {
        index: 0,
        actualRpm: 1411,
        targetRpm: 1411,
        minRpm: 1350,
        maxRpm: 6250,
        mode: 'auto',
        percent: 1.2,
      },
      {
        index: 1,
        actualRpm: 1525,
        targetRpm: 1525,
        minRpm: 1350,
        maxRpm: 6750,
        mode: 'auto',
        percent: 3.2,
      },
    ];
    const transport: FanTransport = {
      readFans: () => fans.map((f) => ({ ...f })),
      readHotspotTempC: () => liveTemp,
      applyWrites(reqs) {
        for (const req of reqs) {
          const f = fans[req.fanIndex]!;
          if (req.kind === 'auto') {
            f.mode = 'auto';
            f.targetRpm = 0;
            f.actualRpm = 0;
            f.percent = 0;
          } else {
            f.mode = 'manual';
            f.targetRpm = req.targetRpm;
            f.actualRpm = req.targetRpm;
            f.percent =
              Math.round(
                ((f.actualRpm - f.minRpm) / (f.maxRpm - f.minRpm)) * 1000,
              ) / 10;
          }
        }
        return fans.map((f) => ({ ...f }));
      },
      isMacsFanControlRunning: () => false,
    };
    let saved: FanPersistedState | null = null;
    const stateStore: FanStateStore = {
      path: '/stub/state.json',
      read: () => saved,
      write(next) {
        saved = next;
      },
    };
    let installed = false;
    const persistOps: PersistDaemonOps = {
      getStatus: () => ({
        installed,
        running: installed,
        label: 'com.iyowei.fan',
        plistPath: '/stub/plist',
        daemonScriptPath: '/stub/fan-helper',
        statePath: '/stub/state.json',
        logPath: '/stub/fan.log',
        state: saved,
      }),
      install() {
        installed = true;
        return this.getStatus();
      },
      uninstall() {
        installed = false;
        return this.getStatus();
      },
    };
    const home = makeIsolatedHome();
    const run = async (argv: string[]) => {
      const out: string[] = [];
      const err: string[] = [];
      const code = await runCli(argv, {
        transport,
        stateStore,
        persistOps,
        homedir: home,
        env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
        stdoutColor: false,
        stderrColor: false,
        out: (l) => out.push(l),
        err: (l) => err.push(l),
      });
      return { code, out: out.join('\n'), err: err.join('\n') };
    };

    // 1. 只读 fan boost 展示默认 45°C -> 63°C (无需安装守护)
    const view0 = await run(['boost']);
    expect(view0.code).toBe(0);
    expect(view0.out).toContain('45°C -> 63°C (默认 · 积极散热)');
    expect(view0.out).toContain('默认策略散热很积极');
    expect(installed).toBe(false);

    // 2. 83.7°C 下执行 fan auto 立刻满速积极散热并自动启用守护
    const hotAuto = await run(['auto']);
    expect(hotAuto.code).toBe(0);
    expect(installed).toBe(true);
    expect(hotAuto.out).toContain(
      '已保存为系统自动温控 · 45°C->63°C 积极散热 (fan boost 可调)',
    );
    expect(fans[0]!.mode).toBe('manual');
    expect(fans[0]!.targetRpm).toBe(6250);

    // 3. 降温至 55°C: 默认满速 63°C 下单传 60 温差不足 5°C 被拦截并建议双传
    liveTemp = 55;
    const narrow = await run(['boost', '60']);
    expect(narrow.code).toBe(1);
    expect(narrow.err).toContain('fan boost 60 78');

    // 双传 60°C 78°C 落盘双阈值并立即释放回 auto
    const setRange = await run(['boost', '60°C', '78°C']);
    expect(setRange.code).toBe(0);
    expect(setRange.out).toContain(
      '已保存积极散热曲线 (60°C 起线性提速 -> 78°C 满速)',
    );
    expect(stateStore.read()?.boostTempC).toBe(60);
    expect(stateStore.read()?.boostFullTempC).toBe(78);
    expect(fans[0]!.mode).toBe('auto');

    // 4. status 与 persist 面板均展示自定义 60°C -> 78°C 曲线
    const st = await run(['status']);
    expect(st.out).toContain('60°C->78°C 积极散热');
    const pst = await run(['persist', 'status']);
    expect(pst.out).toContain('60°C -> 78°C (自定义)');

    // 5. fan boost default 恢复默认 45->63°C -> 55°C > 45°C 立刻重新提速
    const reset = await run(['boost', 'default']);
    expect(reset.code).toBe(0);
    expect(reset.out).toContain(
      '已恢复默认积极散热曲线 (45°C 起线性提速 -> 63°C 满速)',
    );
    expect(stateStore.read()?.boostTempC).toBeUndefined();
    expect(stateStore.read()?.boostFullTempC).toBeUndefined();
    expect(fans[0]!.mode).toBe('manual');

    // 6. 越界、窄跨度、负满速与 default 附带参数返回结构化 INVALID_TEMPERATURE (英文零 CJK), 第 3 位置参数返回 INVALID_ARGUMENT
    for (const badArgs of [
      ['20'],
      ['60'],
      ['60..62'],
      ['45', '-5'],
      ['default', '70'],
    ]) {
      const badEn = await run(['boost', ...badArgs, '--lang', 'en', '--json']);
      expect(badEn.code).toBe(1);
      const badObj = JSON.parse(badEn.err) as {
        ok: boolean;
        error: { code: string; message: string };
      };
      expect(badObj.ok).toBe(false);
      expect(badObj.error.code).toBe('INVALID_TEMPERATURE');
      expect(badObj.error.message).not.toMatch(/[\u4e00-\u9fff]/);
    }
    const extraArg = await run([
      'boost',
      '45',
      '63',
      '70',
      '--lang',
      'en',
      '--json',
    ]);
    expect(extraArg.code).toBe(1);
    expect(JSON.parse(extraArg.err)).toMatchObject({
      ok: false,
      error: { code: 'INVALID_ARGUMENT' },
    });
  });
});
