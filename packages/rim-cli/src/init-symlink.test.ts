/**
 * rim-cli P1 安全回归: init 拒绝经符号链接读写配置文件。
 */
import { describe, expect, test } from 'bun:test';

import {
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { runInitCommand } from './init.ts';

describe('rim-cli init 符号链接防护', () => {
  test('拒绝覆盖悬空/存在符号链接目标且不触碰被指向文件', async () => {
    if (process.platform === 'win32') return;
    const dir = mkdtempSync(join(tmpdir(), 'rim-cli-init-sym-'));
    try {
      const victim = join(dir, 'victim.txt');
      writeFileSync(victim, 'ORIGINAL', 'utf8');
      symlinkSync(victim, join(dir, '.rim.json'));
      const errs: string[] = [];
      const rc = await runInitCommand({
        cwd: dir,
        yes: true,
        force: true,
        json: true,
        interactive: false,
        locale: 'en',
        out: () => {},
        err: (line) => errs.push(line),
      });
      expect(rc).toBe(1);
      expect(readFileSync(victim, 'utf8')).toBe('ORIGINAL');
      expect(errs.join('\n')).toContain('UNSAFE_CONFIG_PATH');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
