/**
 * `@iyowei/codd` 短密码上下文脱敏与子进程输出上限回归测试。
 */
import { describe, expect, test } from 'bun:test';

import { redactMongoUris } from './index.ts';
import { spawnChecked } from './migrate-io.ts';
import { MigrateError } from './migrate-types.ts';

describe('@iyowei/codd migrate redaction & spawn output cap', () => {
  test('redactMongoUris 对 1-3 位短密码仅在凭据上下文打码且不误伤普通文本', () => {
    expect(
      redactMongoUris('connect failed: password=ab user=admin', ['ab']),
    ).toBe('connect failed: password=[**REDACTED**] user=admin');
    expect(redactMongoUris('{"password":"x","host":"h"}', ['x'])).toBe(
      '{"password":"[**REDACTED**]","host":"h"}',
    );
    expect(redactMongoUris('mongodb://u:ab@host:27017/db', ['ab'])).toBe(
      'mongodb://[**REDACTED**]@host:27017/db',
    );
    expect(redactMongoUris('ab normal text mentions ab', ['ab'])).toBe(
      'ab normal text mentions ab',
    );
  });

  test('spawnChecked 拦截超限输出并拒绝结构化 MIGRATE_ERROR', async () => {
    const script = 'process.stdout.write("x".repeat(2 * 1024 * 1024))';
    let caught: unknown;
    try {
      await spawnChecked({
        bin: process.execPath,
        args: ['-e', script],
        timeoutMs: 10_000,
        maxOutputBytes: 1024 * 1024,
      });
    } catch (err) {
      caught = err;
    }
    expect(caught).toBeInstanceOf(MigrateError);
    expect((caught as MigrateError).code).toBe('MIGRATE_ERROR');
    expect((caught as Error).message).toContain('output exceeded');
    const ok = await spawnChecked({
      bin: process.execPath,
      args: ['-e', 'process.stdout.write("ok")'],
      timeoutMs: 10_000,
    });
    expect(ok.code).toBe(0);
    expect(ok.stdout).toBe('ok');
  }, 30_000);
});
