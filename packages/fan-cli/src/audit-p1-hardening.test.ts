/**
 * fan-cli 终端输出注入回归: 持久化路径 / 状态错误 / 守护同步告警中的 ANSI、OSC 与 BiDi 必须被净化。
 */
import { describe, expect, test } from 'bun:test';

import type { FanStatusReport } from '@iyowei/fan';

import { renderPersistStatus } from './render-persist.ts';
import { renderWarningLines } from './render-primitives.ts';
import { renderReport } from './render.ts';

const ESC = String.fromCharCode(0x1b);
const BEL = String.fromCharCode(0x07);
const BIDI = '\u202e';
const OSC52 = `${ESC}]52;c;cHduZWQ=${BEL}`;
const DANGEROUS = `${ESC}[31mRED${ESC}[0m${OSC52}${BIDI}`;

function expectNoTerminalInjection(text: string): void {
  expect(text).not.toContain(ESC);
  expect(text).not.toContain(BEL);
  expect(text).not.toContain(']52;');
  expect(text).not.toContain(BIDI);
}

describe('fan-cli 终端注入净化回归', () => {
  test('renderPersistStatus 净化状态路径、socket 路径与状态错误', () => {
    const output = renderPersistStatus(
      {
        installed: true,
        running: true,
        label: `com.iyowei.fan${OSC52}`,
        plistPath: `/Library/LaunchDaemons/${DANGEROUS}.plist`,
        daemonScriptPath: `/Library/Application Support/iyowei-fan/${DANGEROUS}`,
        statePath: `/tmp/${DANGEROUS}/state.json`,
        logPath: `/var/log/${DANGEROUS}.log`,
        socketPath: `/tmp/${DANGEROUS}/fan.sock`,
        ipcReady: false,
        state: null,
        stateError: `Persisted state file is corrupted: ${DANGEROUS}`,
      },
      { color: false, json: false, locale: 'en' },
    );
    expectNoTerminalInjection(output);
    expect(output).toContain('State File');
    expect(output).toContain('state.json');
  });

  test('renderWarningLines / renderReport 净化守护同步明细与损坏状态告警', () => {
    const lines = renderWarningLines(
      {
        code: 'DAEMON_SYNC_FAILED',
        message: `Background daemon sync skipped (${DANGEROUS})`,
        detail: `launchctl failed: ${DANGEROUS}`,
      },
      'en',
      false,
    );
    expectNoTerminalInjection(lines.join('\n'));

    const report: FanStatusReport = {
      fans: [],
      macsFanControlRunning: false,
      warnings: [
        {
          code: 'STATE_CORRUPT',
          message: `持久化状态文件损坏: ${DANGEROUS}`,
        },
      ],
    };
    const rendered = renderReport(report, {
      color: false,
      json: false,
      locale: 'en',
    });
    expectNoTerminalInjection(rendered);
    expect(rendered).toContain('Persisted state file is corrupted');
  });
});
