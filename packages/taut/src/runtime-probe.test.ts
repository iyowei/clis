/**
 * `@iyowei/taut` runtime 稳态探针单测: `/proc` 与 `ps` 解析、指标汇总、预算裁定与派生进程清理。
 */
import { describe, expect, test } from 'bun:test';

import {
  ALL_DIMENSIONS,
  DEFAULT_DIMENSIONS,
  computeRuntimeMetrics,
  parseProcStatCpuSeconds,
  parseProcStatusMetrics,
  parsePsProcessMetrics,
  parsePsTimeSeconds,
  runRuntimeProbe,
  sampleProcessOnce,
} from './index.ts';

describe('@iyowei/taut runtime steady-state probe', () => {
  test('解析 Linux /proc 与跨平台 ps 进程指标', () => {
    const status = parseProcStatusMetrics(
      [
        'Name:\tprober',
        'VmRSS:\t    9108 kB',
        'RssAnon:\t    2816 kB',
        'Threads:\t4',
      ].join('\n'),
    );
    expect(status).toEqual({
      rssBytes: 9108 * 1024,
      anonBytes: 2816 * 1024,
      threads: 4,
    });
    expect(parseProcStatusMetrics('Name:\tprober\n')).toBeNull();

    // fields after ')' : state(3) + 10 zeros + utime(14)=150 + stime(15)=50
    const stat = `1234 (pro ber) S ${Array(10).fill('0').join(' ')} 150 50 0`;
    expect(parseProcStatCpuSeconds(stat)).toBe(2);
    expect(parseProcStatCpuSeconds('invalid')).toBeNull();

    expect(parsePsTimeSeconds('01:02:03.50')).toBe(3723.5);
    expect(parsePsTimeSeconds('12:03')).toBe(723);
    expect(parsePsTimeSeconds('1-02:03:04')).toBe(93_784);
    expect(parsePsTimeSeconds('--')).toBeNull();

    expect(parsePsProcessMetrics('  9108 00:00:04 4\n')).toEqual({
      rssBytes: 9108 * 1024,
      anonBytes: null,
      threads: 4,
      cpuSeconds: 4,
    });
    expect(parsePsProcessMetrics('')).toBeNull();
  });

  test('computeRuntimeMetrics 计算峰值/增长/平均 CPU', () => {
    const metrics = computeRuntimeMetrics({
      pid: 42,
      platform: 'linux',
      samples: [
        {
          tsMs: 0,
          rssBytes: 10 * 1024 * 1024,
          anonBytes: 3 * 1024 * 1024,
          threads: 4,
          cpuSeconds: 1,
          rssMb: 10,
          anonMb: 3,
        },
        {
          tsMs: 2000,
          rssBytes: 12 * 1024 * 1024,
          anonBytes: 4 * 1024 * 1024,
          threads: 5,
          cpuSeconds: 1.4,
          rssMb: 12,
          anonMb: 4,
        },
      ],
    });
    expect(metrics).toEqual({
      pid: 42,
      platform: 'linux',
      samples: 2,
      windowMs: 2000,
      rssMbMax: 12,
      rssMbLast: 12,
      anonMbMax: 4,
      growthMb: 2,
      cpuPctAvg: 20,
      threadsMax: 5,
    });
  });

  test('runRuntimeProbe 通过预算与超限时产出稳定错误', () => {
    const snapshots = [
      {
        rssBytes: 10 * 1024 * 1024,
        anonBytes: 3 * 1024 * 1024,
        threads: 4,
        cpuSeconds: 1.0,
      },
      {
        rssBytes: 10.5 * 1024 * 1024,
        anonBytes: 3.2 * 1024 * 1024,
        threads: 4,
        cpuSeconds: 1.1,
      },
      {
        rssBytes: 11 * 1024 * 1024,
        anonBytes: 3.4 * 1024 * 1024,
        threads: 5,
        cpuSeconds: 1.2,
      },
    ];
    let idx = 0;
    let clock = 0;
    const deps = {
      sampleProcess: () => {
        const i = idx;
        idx += 1;
        return snapshots[Math.min(i, snapshots.length - 1)]!;
      },
      sleep: (ms: number) => {
        clock += ms;
      },
      now: () => clock,
    };
    const ok = runRuntimeProbe({
      runtime: {
        pid: 4242,
        sampleWindowMs: 1000,
        sampleIntervalMs: 500,
        maxRssMb: 32,
        maxAnonMb: 8,
        maxCpuPct: 30,
        maxGrowthMb: 2,
      },
      locale: 'en',
      platform: 'linux',
      deps,
    });
    expect(ok.status).toBe('pass');
    expect(ok.runtime?.samples).toBe(3);
    expect(ok.runtime?.cpuPctAvg).toBe(20);
    expect(ok.runtime?.growthMb).toBe(1);
    expect(ok.findings.some((f) => f.rule === 'runtime/steady-state')).toBe(
      true,
    );
    expect(/[\u4E00-\u9FFF]/.test(JSON.stringify(ok))).toBe(false);

    idx = 0;
    clock = 0;
    const bad = runRuntimeProbe({
      runtime: {
        pid: 4242,
        sampleWindowMs: 1000,
        sampleIntervalMs: 500,
        maxRssMb: 1,
        maxAnonMb: 1,
        maxCpuPct: 1,
        maxGrowthMb: 0.1,
      },
      locale: 'en',
      platform: 'linux',
      deps,
    });
    expect(bad.status).toBe('fail');
    const rules = bad.findings.map((f) => f.rule);
    expect(rules).toContain('runtime/memory-budget');
    expect(rules).toContain('runtime/anon-budget');
    expect(rules).toContain('runtime/memory-growth');
    expect(rules).toContain('runtime/cpu-budget');
  });

  test('runRuntimeProbe 支持无 shell 启动命令并在结束后发送 SIGTERM', () => {
    let killed = false;
    const result = runRuntimeProbe({
      runtime: {
        command: 'demo-service',
        args: ['--port', '0'],
        sampleWindowMs: 1000,
        sampleIntervalMs: 500,
        maxRssMb: 16,
      },
      locale: 'en',
      platform: 'linux',
      deps: {
        spawnChild: (command, args) => {
          expect(command).toBe('demo-service');
          expect(args).toEqual(['--port', '0']);
          return {
            pid: 777,
            kill: () => {
              killed = true;
              return true;
            },
          };
        },
        sampleProcess: () => ({
          rssBytes: 8 * 1024 * 1024,
          anonBytes: 2 * 1024 * 1024,
          threads: 2,
          cpuSeconds: 0.5,
        }),
        sleep: () => {},
        now: () => 0,
      },
    });
    expect(result.status).toBe('pass');
    expect(result.runtime?.pid).toBe(777);
    expect(killed).toBe(true);

    const skipped = runRuntimeProbe({ locale: 'en', platform: 'linux' });
    expect(skipped.status).toBe('skipped');
    expect(skipped.reason).toContain('--runtime-pid');
    expect(DEFAULT_DIMENSIONS).toEqual(['dead', 'copy', 'artifact']);
    expect(ALL_DIMENSIONS).toEqual(['dead', 'copy', 'artifact', 'runtime']);
  });
});

describe('@iyowei/taut process sampling fallback', () => {
  test('sampleProcessOnce 在 macOS 回退到 BSD ps 并统计线程数', () => {
    const calls: string[][] = [];
    const snap = sampleProcessOnce({
      pid: 321,
      platform: 'darwin',
      readFile: () => '',
      exec: (_cmd, args) => {
        calls.push([...args]);
        if (args[0] === '-M') {
          return {
            status: 0,
            stdout:
              'USER PID TT %CPU STAT PRI STIME UTIME COMMAND\nme 321 s001 0.0 S 31T 0:00.00 0:00.00 app\nme 322 s002 0.0 S 31T 0:00.00 0:00.00 app\n',
            stderr: '',
          };
        }
        return { status: 0, stdout: '4096 0:01.50\n', stderr: '' };
      },
    });
    expect(snap).toEqual({
      rssBytes: 4096 * 1024,
      anonBytes: null,
      threads: 2,
      cpuSeconds: 1.5,
    });
    expect(calls[0]).toEqual(['-o', 'rss=,time=', '-p', '321']);
    expect(calls[1]).toEqual(['-M', '-p', '321']);
  });
});
