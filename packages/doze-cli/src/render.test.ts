import { describe, expect, test } from 'bun:test';

import type { DozeDoctorReport, DozeReport } from '@iyowei/doze';

import {
  renderDoctorReport,
  renderDozeReport,
  renderListReport,
  renderProgressLine,
} from './render.ts';

const CJK_RE = /[\u4e00-\u9fff]/;

describe('@iyowei/doze-cli 视图渲染', () => {
  test('renderDozeReport 覆盖全部 5 种状态与 JSON / 英文零 CJK', () => {
    const base: DozeReport = {
      target: 'win',
      ssh: 'win',
      os: 'windows',
      mode: 'sleep',
      status: 'asleep',
      dispatched: true,
      delayMs: 1_500,
      probeMethod: 'tcp',
      host: '192.168.1.50',
      port: 22,
      remoteCommand: 'PowrProf.dll::SetSuspendState',
      warnings: [],
      elapsedMs: 3_200,
    };

    for (const status of [
      'already-offline',
      'dry-run',
      'dispatched',
      'asleep',
      'timeout',
    ] as const) {
      const zh = renderDozeReport(
        {
          ...base,
          status,
          ...(status === 'dry-run'
            ? {
                plannedCommand:
                  'PowrProf.dll::SetSuspendState(hibernate=false)',
              }
            : {}),
        },
        { color: false, json: false, locale: 'zh' },
      );
      expect(zh).toContain('DOZE');
      const en = renderDozeReport(
        { ...base, status },
        { color: false, json: false, locale: 'en' },
      );
      expect(CJK_RE.test(en)).toBe(false);
    }

    const jsonOut = renderDozeReport(base, {
      color: false,
      json: true,
      locale: 'en',
    });
    expect((JSON.parse(jsonOut) as DozeReport).status).toBe('asleep');
  });

  test('renderListReport 与 renderDoctorReport 正确呈现唤醒锁与零配置状态', () => {
    const emptyList = renderListReport('/tmp/config.json', null, {
      color: false,
      json: false,
      locale: 'en',
    });
    expect(CJK_RE.test(emptyList)).toBe(false);
    expect(emptyList).toContain('doze <ssh-host>');

    const populated = renderListReport(
      '/tmp/config.json',
      {
        version: 1,
        defaultTarget: 'win',
        targets: { win: { ssh: 'win', os: 'windows', hibernate: true } },
      },
      { color: false, json: false, locale: 'zh' },
    );
    expect(populated).toContain('* win');
    expect(populated).toContain('hibernate');

    const doc: DozeDoctorReport = {
      configPath: '/tmp/config.json',
      configExists: false,
      targetName: 'win',
      targetFromConfig: false,
      ssh: 'win',
      sshBinAvailable: true,
      sshBin: '/usr/bin/ssh',
      tcpReachable: true,
      tcpLatencyMs: 6,
      sshReachable: true,
      remoteOs: 'windows',
      canSleep: true,
      hibernateAllowed: true,
      sleepCommand: 'PowrProf.dll::SetSuspendState',
      blockers: [
        {
          category: 'SYSTEM/PROCESS',
          process: 'obs64.exe',
          reason: 'Recording',
        },
      ],
      warnings: [],
    };
    const docEn = renderDoctorReport(doc, {
      color: false,
      json: false,
      locale: 'en',
    });
    expect(CJK_RE.test(docEn)).toBe(false);
    expect(docEn).toContain('obs64.exe');
    expect(docEn).toContain('Sleep ready');

    // SSH 未连通或未识别出远端 OS 时, 绝不误打印绿色“未发现活跃唤醒锁”
    const offlineDoc = renderDoctorReport(
      {
        ...doc,
        sshReachable: false,
        remoteOs: undefined,
        canSleep: undefined,
        hibernateAllowed: undefined,
        blockers: [],
        error: 'SSH timed out',
      },
      { color: false, json: false, locale: 'en' },
    );
    expect(offlineDoc).toContain('SSH timed out');
    expect(offlineDoc).not.toContain('No active sleep blockers detected');
  });

  test('renderProgressLine 覆盖 4 个阶段且英文无中文字符', () => {
    const phases = [
      { phase: 'precheck' as const, host: '192.168.1.50', port: 22 },
      { phase: 'detect-os' as const, ssh: 'win' },
      {
        phase: 'dispatch' as const,
        ssh: 'win',
        os: 'windows' as const,
        mode: 'sleep' as const,
      },
      {
        phase: 'waiting' as const,
        endpoint: '192.168.1.50:22',
        elapsedMs: 4_000,
        timeoutMs: 30_000,
        attempt: 2,
      },
    ];
    for (const ev of phases) {
      const en = renderProgressLine(ev, 1, false, 'en');
      expect(CJK_RE.test(en)).toBe(false);
      expect(en.length).toBeGreaterThan(5);
    }
  });
});
