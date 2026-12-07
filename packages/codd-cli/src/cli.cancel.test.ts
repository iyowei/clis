/**
 * `@iyowei/codd-cli` 向导取消态契约测试:
 * 锁定 stdin 提前关闭/取消时输出 `!` 警示提示 (而非红色错误叉 `✕`) 到交互流并退出码 `130`, 且零文件写入。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const CLI_ENTRY = fileURLToPath(new URL('./cli.ts', import.meta.url));

describe('codd wizard 取消态与退出码 130', () => {
  test('EOF 取消在 stderr 给出警示字形 `!` (无 `✕`) 并返回退出码 130', () => {
    const workDir = mkdtempSync(join(tmpdir(), 'codd-cancel-test-'));
    try {
      const res = spawnSync('bun', [CLI_ENTRY, 'wizard', '--dry-run'], {
        cwd: workDir,
        input: '',
        encoding: 'utf8',
        env: { ...process.env, NO_COLOR: '1', CLIS_TEST_OS_LOCALE: 'zh-CN' },
        timeout: 15_000,
      });

      expect(res.status, res.stderr).toBe(130);
      expect(res.stderr).toContain('!');
      expect(res.stderr).toContain('已取消配置向导');
      expect(res.stderr).not.toContain('✕');
      expect(existsSync(join(workDir, 'dist'))).toBe(false);
      expect(existsSync(join(workDir, '.codd-state'))).toBe(false);
    } finally {
      rmSync(workDir, { recursive: true, force: true });
    }
  }, 20_000);

  test('缺失清单失败时绝不先向 stdout 吐出「已读取配置文件」成功顶栏', () => {
    const workDir = mkdtempSync(join(tmpdir(), 'codd-missing-header-'));
    try {
      const res = spawnSync('bun', [CLI_ENTRY, 'missing.json', '--dry-run'], {
        cwd: workDir,
        encoding: 'utf8',
        env: { ...process.env, NO_COLOR: '1', CLIS_TEST_OS_LOCALE: 'zh-CN' },
        timeout: 15_000,
      });
      expect(res.status).toBe(1);
      expect(res.stdout.trim()).toBe('');
      expect(res.stderr).toContain('找不到清单文件');
    } finally {
      rmSync(workDir, { recursive: true, force: true });
    }
  }, 20_000);
});
