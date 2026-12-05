/**
 * `status -w/--watch` 原地重绘面板与轮询契约测试:
 * - `renderWatchPanel` 中英文 Apple HIG 栅格、着色去色等价、列对齐与零 CJK 守卫
 * - `runWatchLoop(inPlace=true)` 首帧隐藏光标、后续帧原地擦除重绘、软折行/增删告警动态行数、SIGINT 定格洁净末帧并恢复光标
 * - 异常抛出与 EPIPE 断管时的光标恢复与退出码守卫, 以及 `--json` 强制流式 NDJSON 优先级
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { stripAnsi } from '@iyowei/cli-tty';
import {
  type FanController,
  FanError,
  type FanStatusReport,
  type FanTransport,
} from '@iyowei/fan';

import { runCli } from './cli.ts';
import { BAR_BLOCK, displayWidth, renderWatchPanel } from './render.ts';
import {
  armSigintTeardownShield,
  resolveLiveStdoutIo,
  runWatchLoop,
  visualLineCount,
} from './watch-loop.ts';

const CJK_RE = /[\u4e00-\u9fff]/;
const ESC = String.fromCharCode(0x1b);
const CURSOR_UP_ERASE_RE = new RegExp(`^${ESC}\\[(\\d+)A\\r${ESC}\\[0J`);
const SGR_COLOR_RE = new RegExp(`${ESC}\\[[0-9;]*m`);

function parseCursorUpEraseLines(chunk: string): number | null {
  const m = CURSOR_UP_ERASE_RE.exec(chunk);
  return m === null ? null : Number(m[1]);
}

function makeCodedError(
  message: string,
  code: string,
): Error & { code: string } {
  const err = new Error(message) as Error & { code: string };
  err.code = code;
  return err;
}

const tempHomes: string[] = [];

afterEach(() => {
  for (const dir of tempHomes.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function makeIsolatedHome(): string {
  const dir = mkdtempSync(join(tmpdir(), 'fan-watch-test-'));
  tempHomes.push(dir);
  return dir;
}

function makeReport(rpm: number, extraWarning?: string): FanStatusReport {
  return {
    fans: [
      {
        index: 0,
        actualRpm: rpm,
        targetRpm: 6250,
        minRpm: 1350,
        maxRpm: 6250,
        mode: 'manual',
        percent: Math.max(0, Math.min(100, ((rpm - 1350) / 4900) * 100)),
      },
    ],
    hotspotTempC: 48.2,
    macsFanControlRunning: extraWarning !== undefined,
    persisted: {
      version: 1,
      updatedAt: '2026-12-06T00:00:00.000Z',
      fans: { '0': { mode: 'manual', kind: 'percent', value: 100 } },
    },
    warnings:
      extraWarning !== undefined
        ? [{ code: 'MACS_FAN_CONTROL_RUNNING', message: extraWarning }]
        : [],
  };
}

function makeStubController(statusFn: () => FanStatusReport): FanController {
  const unused = (): never => {
    throw new Error('unused');
  };
  return {
    status: statusFn,
    set: unused,
    max: unused,
    min: unused,
    auto: unused,
    apply: unused,
    setBoostTemp: unused,
  };
}

describe('renderWatchPanel 原地刷新面板渲染', () => {
  test('中英文面板保持 66 / 69 列对齐、着色去色逐字等价且英文零 CJK', () => {
    const report = makeReport(6250);
    const zhPlain = renderWatchPanel(report, {
      timestamp: '01:44:34',
      intervalSec: 1,
      color: false,
      locale: 'zh',
    });
    const zhColor = renderWatchPanel(report, {
      timestamp: '01:44:34',
      intervalSec: 1,
      color: true,
      locale: 'zh',
    });
    expect(zhPlain).not.toContain('\u001B');
    expect(stripAnsi(zhColor)).toBe(zhPlain);
    expect(zhPlain).toContain('核心 48.2°C · AppleSMC');
    expect(zhPlain).toContain(
      '● 实时监控  01:44:34 · 每 1s 刷新 (Ctrl+C 退出)',
    );
    for (const line of zhPlain
      .split('\n')
      .filter(
        (l) => l.includes(`${BAR_BLOCK} FAN`) || l.startsWith('  Fan '),
      )) {
      expect(displayWidth(line)).toBe(66);
    }
    for (const line of zhPlain.split('\n')) {
      expect(displayWidth(line)).toBeLessThanOrEqual(66);
    }

    const enPlain = renderWatchPanel(report, {
      timestamp: '01:44:34.5',
      intervalSec: 0.5,
      color: false,
      locale: 'en',
    });
    const enColor = renderWatchPanel(report, {
      timestamp: '01:44:34.5',
      intervalSec: 0.5,
      color: true,
      locale: 'en',
    });
    expect(enPlain).not.toContain('\u001B');
    expect(stripAnsi(enColor)).toBe(enPlain);
    expect(enPlain).not.toMatch(CJK_RE);
    expect(enPlain).toContain(
      '● Live Watch    01:44:34.5 · Every 0.5s (Ctrl+C to stop)',
    );
    // Saved Preset 与 Live Watch 值列左对齐到同一列
    const presetLine = enPlain
      .split('\n')
      .find((l) => l.includes('Saved Preset'))!;
    const liveLine = enPlain.split('\n').find((l) => l.includes('Live Watch'))!;
    expect(presetLine.indexOf('100%')).toBe(liveLine.indexOf('01:44:34.5'));
    for (const line of enPlain
      .split('\n')
      .filter(
        (l) => l.includes(`${BAR_BLOCK} FAN`) || l.startsWith('  Fan '),
      )) {
      expect(displayWidth(line)).toBe(69);
    }
  });
});

describe('runWatchLoop TTY 原地刷新生命周期', () => {
  test('多拍原地重绘、动态行数增减与 SIGINT 洁净定格末帧并恢复光标', async () => {
    const snapshots = [
      makeReport(3000),
      makeReport(3500, 'Macs Fan Control running'),
      makeReport(4000),
    ];
    let idx = 0;
    const chunks: string[] = [];
    const controller = makeStubController(() => {
      const snap = snapshots[Math.min(idx, snapshots.length - 1)]!;
      idx += 1;
      return snap;
    });

    const code = await runWatchLoop({
      controller,
      fanIndex: undefined,
      intervalSec: 0.1,
      color: true,
      locale: 'zh',
      out: () => {},
      inPlace: true,
      writeRaw: (chunk) => {
        chunks.push(chunk);
        // 第 3 帧落盘瞬间同步发 SIGINT, 消除弱核 CI 定时竞态, 精确断言 4 帧序列
        if (chunks.length === 3) {
          process.emit('SIGINT', 'SIGINT');
        }
      },
      getColumns: () => 80,
      watchStdoutPipe: false,
    });

    expect(code).toBe(0);
    expect(chunks.length).toBe(4);
    // 第 1 帧: 隐藏光标 + 含 0.1s 十分位时间戳与实时监控底栏
    expect(chunks[0]!.startsWith('\u001B[?25l')).toBe(true);
    expect(chunks[0]).toContain('3000');
    expect(chunks[0]).toContain('每 0.1s 刷新');
    expect(stripAnsi(chunks[0]!)).toMatch(/\d{2}:\d{2}:\d{2}\.\d/);

    // 第 2 帧: 原地回退擦除后绘制新转速与新增告警
    const up2 = parseCursorUpEraseLines(chunks[1]!);
    expect(up2).not.toBeNull();
    expect(chunks[1]).toContain('3500');
    expect(chunks[1]).toContain('Macs Fan Control running');

    // 第 3 帧: 告警消失后回退行数比第 2 帧更大 (防残留幽灵行)
    const up3 = parseCursorUpEraseLines(chunks[2]!);
    expect(up3).not.toBeNull();
    expect(up3!).toBeGreaterThan(up2!);
    expect(chunks[2]).toContain('4000');

    // 末帧: 收到 SIGINT 后移除实时监控底栏并恢复光标
    const finalChunk = chunks[chunks.length - 1]!;
    expect(parseCursorUpEraseLines(finalChunk)).not.toBeNull();
    expect(finalChunk.endsWith('\u001B[?25h')).toBe(true);
    expect(finalChunk).toContain('4000');
    expect(finalChunk).not.toContain('实时监控');
    expect(finalChunk).not.toContain('Ctrl+C');
  });

  test('长周期睡眠中收到 SIGINT 立即唤醒定格末帧, 首拍采样途中中断直接输出静态面板', async () => {
    const sleepChunks: string[] = [];
    let sigTimer: ReturnType<typeof setTimeout> | undefined;
    const start = Date.now();
    try {
      const sleepCode = await runWatchLoop({
        controller: makeStubController(() => makeReport(2900)),
        fanIndex: undefined,
        intervalSec: 30,
        color: false,
        locale: 'zh',
        out: () => {},
        inPlace: true,
        writeRaw: (c) => {
          sleepChunks.push(c);
          if (sleepChunks.length === 1) {
            sigTimer = setTimeout(() => process.emit('SIGINT', 'SIGINT'), 25);
          }
        },
        watchStdoutPipe: false,
      });
      expect(sleepCode).toBe(0);
    } finally {
      if (sigTimer !== undefined) clearTimeout(sigTimer);
    }
    expect(Date.now() - start).toBeLessThan(1500);
    expect(sleepChunks.length).toBe(2);
    expect(sleepChunks[0]).toContain('实时监控');
    expect(sleepChunks[1]).not.toContain('实时监控');
    expect(sleepChunks[1]!.endsWith('\u001B[?25h')).toBe(true);

    // 首拍采样期间同步抵达 SIGINT: 零隐藏光标、直接输出 1 帧静态面板退出 0
    const firstTickChunks: string[] = [];
    const firstCode = await runWatchLoop({
      controller: makeStubController(() => {
        process.emit('SIGINT', 'SIGINT');
        return makeReport(2700);
      }),
      fanIndex: undefined,
      intervalSec: 30,
      color: false,
      locale: 'zh',
      out: () => {},
      inPlace: true,
      writeRaw: (c) => firstTickChunks.push(c),
      watchStdoutPipe: false,
    });
    expect(firstCode).toBe(0);
    expect(firstTickChunks.length).toBe(1);
    expect(firstTickChunks[0]).not.toContain('\u001B[?25l');
    expect(firstTickChunks[0]).not.toContain('实时监控');
    expect(firstTickChunks[0]).toContain('2700');

    // visualLineCount 防御 NaN/Infinity/0; armSigintTeardownShield 单例不重复累加监听
    expect(visualLineCount('a\nb\nc', Number.NaN)).toBe(3);
    expect(visualLineCount('a\nb\nc', Number.POSITIVE_INFINITY)).toBe(3);
    expect(visualLineCount('a\nb\nc', 0)).toBe(3);
    armSigintTeardownShield(50);
    const afterFirst = process.listenerCount('SIGINT');
    armSigintTeardownShield(50);
    armSigintTeardownShield(50);
    expect(process.listenerCount('SIGINT')).toBe(afterFirst);
  });

  test('窄终端软折行按物理行数回退, 采集中抛错时仍恢复隐藏光标', async () => {
    let calls = 0;
    const chunks: string[] = [];
    const controller = makeStubController(() => {
      calls += 1;
      if (calls === 3) {
        throw new FanError('SMC_COMMAND_FAILED', 'sensor read failed');
      }
      return makeReport(2800 + calls * 100);
    });

    let caught: unknown;
    try {
      await runWatchLoop({
        controller,
        fanIndex: undefined,
        intervalSec: 0.1,
        color: false,
        locale: 'en',
        out: () => {},
        inPlace: true,
        writeRaw: (chunk) => chunks.push(chunk),
        getColumns: () => 35,
        watchStdoutPipe: false,
      });
    } catch (error) {
      caught = error;
    }

    expect(caught).toBeInstanceOf(FanError);
    // 35 列终端上 69 列宽的面板必然发生软折行, 回退行数大于逻辑行数
    const logicalLines = stripAnsi(chunks[0]!).replace(/\n$/, '').split('\n');
    const upLines = parseCursorUpEraseLines(chunks[1]!);
    expect(upLines).not.toBeNull();
    expect(upLines!).toBeGreaterThan(logicalLines.length);
    // 异常退出前必须恢复隐藏光标且英文零 CJK
    expect(chunks[chunks.length - 1]).toBe('\u001B[?25h');
    expect(chunks.join('')).not.toMatch(CJK_RE);
  });

  test('原地模式遇管道关闭 (EPIPE/ERR_STREAM_DESTROYED) 退 0, 清理期 EIO 不掩盖原错且卸载监听', async () => {
    for (const codeName of ['EPIPE', 'ERR_STREAM_DESTROYED'] as const) {
      let writes = 0;
      const code = await runWatchLoop({
        controller: makeStubController(() => makeReport(2500)),
        fanIndex: undefined,
        intervalSec: 0.01,
        color: false,
        locale: 'en',
        out: () => {},
        inPlace: true,
        writeRaw: (chunk) => {
          writes += 1;
          // 夹逼 0.01s -> 0.1s 后底栏必须如实展示 0.1s
          if (writes === 1) expect(chunk).toContain('Every 0.1s');
          if (writes >= 2) throw makeCodedError('pipe closed', codeName);
        },
        watchStdoutPipe: false,
      });
      expect(code).toBe(0);
      expect(writes).toBe(2);
    }

    // restoreCursor 写回遇 EIO 绝不掩盖原 FanError, 且 finally 正常卸载本次挂载的 SIGINT 监听 (不受前序护盾到期影响)
    const sigintBefore = new Set(process.listeners('SIGINT'));
    let polls = 0;
    let caught: unknown;
    try {
      await runWatchLoop({
        controller: makeStubController(() => {
          polls += 1;
          if (polls === 2) throw new FanError('SMC_COMMAND_FAILED', 'boom');
          return makeReport(2600);
        }),
        fanIndex: undefined,
        intervalSec: 0.1,
        color: false,
        locale: 'en',
        out: () => {},
        inPlace: true,
        writeRaw: (chunk) => {
          if (chunk === '\u001B[?25h') throw makeCodedError('tty gone', 'EIO');
        },
        watchStdoutPipe: false,
      });
    } catch (error) {
      caught = error;
    }
    expect(caught).toBeInstanceOf(FanError);
    const leakedSigint = process
      .listeners('SIGINT')
      .filter((fn) => !sigintBefore.has(fn));
    expect(leakedSigint).toEqual([]);
  });
});

describe('runCli status -w 编排与降级边界', () => {
  test('runCli 编排: watchInPlace 英文/NO_COLOR 原地无色重绘、非 TTY 单行流与 --json NDJSON 优先级', async () => {
    const home = makeIsolatedHome();
    const transport: FanTransport = {
      readFans: () => makeReport(3100).fans,
      applyWrites: () => makeReport(3100).fans,
      isMacsFanControlRunning: () => false,
    };

    const rawChunks: string[] = [];
    const codeTty = await runCli(['status', '-w', '0.1', '--lang', 'en'], {
      transport,
      stateStore: { path: '/stub/s.json', read: () => null, write: () => {} },
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'zh-CN', NO_COLOR: '1' },
      stderrColor: false,
      watchInPlace: true,
      rawWrite: (c) => {
        rawChunks.push(c);
        if (rawChunks.length === 2) {
          process.emit('SIGINT', 'SIGINT');
        }
      },
      err: () => {},
    });
    expect(codeTty).toBe(0);
    expect(rawChunks.join('')).not.toMatch(CJK_RE);
    // NO_COLOR=1 下零 SGR 着色码, 同时仍正常原地刷新并恢复光标
    expect(rawChunks.join('')).not.toMatch(SGR_COLOR_RE);
    expect(rawChunks[0]).toContain('Live Watch');
    expect(rawChunks[rawChunks.length - 1]).toContain('Fan Status');
    expect(rawChunks[rawChunks.length - 1]).not.toContain('Live Watch');
    expect(rawChunks[rawChunks.length - 1]!.endsWith('\u001B[?25h')).toBe(true);

    // 非 TTY 降级单行流 (英文模式零 CJK、零 ANSI)
    const streamLines: string[] = [];
    const codeStream = await runCli(['status', '-w', '1', '--lang', 'en'], {
      transport,
      stateStore: { path: '/stub/s.json', read: () => null, write: () => {} },
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
      stdoutColor: false,
      stderrColor: false,
      out: (line) => {
        streamLines.push(line);
        process.emit('SIGINT', 'SIGINT');
      },
      err: () => {},
    });
    expect(codeStream).toBe(0);
    expect(streamLines).toHaveLength(1);
    expect(streamLines[0]).toContain('Manual 6250');
    expect(streamLines[0]).not.toContain('\u001B[');
    expect(streamLines[0]).not.toMatch(CJK_RE);

    // --json 时即使传入 watchInPlace=true 也必须输出纯 NDJSON 行流且无 ANSI 光标序列
    const jsonLines: string[] = [];
    const codeJson = await runCli(['status', '-w', '1', '--json'], {
      transport,
      stateStore: { path: '/stub/s.json', read: () => null, write: () => {} },
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
      stdoutColor: false,
      stderrColor: false,
      watchInPlace: true,
      out: (line) => {
        jsonLines.push(line);
        process.emit('SIGINT', 'SIGINT');
      },
      err: () => {},
    });
    expect(codeJson).toBe(0);
    expect(jsonLines).toHaveLength(1);
    expect(jsonLines[0]).not.toContain('\u001B[');
    expect(
      (JSON.parse(jsonLines[0]!) as { timestamp: string; fans: unknown[] })
        .fans,
    ).toHaveLength(1);

    // resolveLiveStdoutIo: TERM=dumb 或注入自定义输出时强制关闭交互态与列宽读取
    const dumbIo = resolveLiveStdoutIo({ env: { TERM: 'dumb' } });
    expect(dumbIo.isInteractiveStdout).toBe(false);
    expect(dumbIo.getColumns).toBeUndefined();
    expect(
      resolveLiveStdoutIo({ env: { TERM: 'xterm-256color' }, out: () => {} })
        .isInteractiveStdout,
    ).toBe(false);
  });
});
