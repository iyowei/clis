/**
 * doze 安全巡检回归: 配置文件体积上限防护。
 */
import { describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { MAX_DOZE_CONFIG_BYTES, loadDozeConfig } from './config.ts';

describe('doze 配置体积护栏', () => {
  test('loadDozeConfig 拒绝超过 1 MiB 的配置文件', () => {
    const dir = mkdtempSync(join(tmpdir(), 'doze-audit-config-'));
    try {
      const configPath = join(dir, 'config.json');
      writeFileSync(configPath, Buffer.alloc(MAX_DOZE_CONFIG_BYTES + 1, 0x20));
      expect(() => loadDozeConfig(configPath, 'en')).toThrow(
        /exceeds size limit/,
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
