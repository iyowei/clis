/**
 * wake 安全巡检回归: 远端 SSH 中继 JSON 目的地净化/上限与配置文件体积上限。
 */
import { describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { MAX_WAKE_CONFIG_BYTES, loadWakeConfig } from './config.ts';
import { parseRelayWakeOutput } from './relay-protocol.ts';

const ESC = String.fromCharCode(0x1b);

describe('wake 远端输出注入与配置体积护栏', () => {
  test('parseRelayWakeOutput 净化并限制远端 destinations 数量与长度', () => {
    const many = Array.from({ length: 50 }, (_, i) =>
      i === 0
        ? `${ESC}[31mRED${ESC}[0m${ESC}]52;c;cHduZWQ=\x07\u202e`
        : `${'x'.repeat(300)}-${String(i)}`,
    );
    const parsed = parseRelayWakeOutput(
      JSON.stringify({ ok: true, packetsSent: 2, destinations: many }),
      'en',
    );
    expect(parsed.ok).toBe(true);
    expect(parsed.destinations?.length).toBe(32);
    const joined = (parsed.destinations ?? []).join('\n');
    expect(joined).not.toContain(ESC);
    expect(joined).not.toContain(']52;');
    expect(joined).not.toContain('\u202e');
    expect((parsed.destinations ?? []).every((d) => d.length <= 128)).toBe(
      true,
    );

    const hugePackets = parseRelayWakeOutput(
      JSON.stringify({ ok: true, packetsSent: 1e300, destinations: [] }),
      'en',
    );
    expect(hugePackets.packetsSent).toBe(1_000_000);
  });

  test('loadWakeConfig 拒绝超过 1 MiB 的配置文件', () => {
    const dir = mkdtempSync(join(tmpdir(), 'wake-audit-config-'));
    try {
      const configPath = join(dir, 'config.json');
      writeFileSync(configPath, Buffer.alloc(MAX_WAKE_CONFIG_BYTES + 1, 0x20));
      expect(() => loadWakeConfig(configPath, 'en')).toThrow(
        /exceeds size limit/,
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
