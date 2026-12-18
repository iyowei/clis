/**
 * wake-cli 终端注入净化回归: 发包目的地列表中的 ANSI/OSC/BiDi 必须被净化。
 */
import { describe, expect, test } from 'bun:test';

import type { WakeReport } from '@iyowei/wake';

import { renderWakeReport } from './render.ts';

const ESC = String.fromCharCode(0x1b);
const BEL = String.fromCharCode(0x07);
const BIDI = '\u202e';

describe('wake-cli 终端注入净化回归', () => {
  test('renderWakeReport 净化 destinations 中的转义序列', () => {
    const report: WakeReport = {
      target: 'workstation',
      status: 'dispatched',
      method: 'relay',
      activeRelay: 'relay-a',
      macs: ['aa:bb:cc:dd:ee:ff'],
      packetsSent: 1,
      destinations: [
        `${ESC}[31mRED${ESC}[0m`,
        `${ESC}]52;c;cHduZWQ=${BEL}${BIDI}`,
      ],
      relayAttempts: [],
      warnings: [],
      elapsedMs: 12,
      dispatched: true,
    };
    const output = renderWakeReport(report, {
      color: false,
      json: false,
      locale: 'en',
    });
    expect(output).not.toContain(ESC);
    expect(output).not.toContain(BEL);
    expect(output).not.toContain(']52;');
    expect(output).not.toContain(BIDI);
  });
});
