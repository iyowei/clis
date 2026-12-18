/**
 * `@iyowei/redd` 短密码上下文脱敏回归测试。
 */
import { describe, expect, test } from 'bun:test';

import { redactRedisSecrets } from './top-parser.ts';

describe('redd top short secret redaction', () => {
  test('1-3 位短密码仅在凭据上下文打码且不误伤普通文本', () => {
    expect(redactRedisSecrets('requirepass=x AUTH admin x ok', ['x'])).toBe(
      'requirepass=*** AUTH admin *** ok',
    );
    expect(redactRedisSecrets('{"password":"y"}', ['y'])).toBe(
      '{"password":"***"}',
    );
    expect(redactRedisSecrets('xy mentions xy', ['xy'])).toBe('xy mentions xy');
  });
});
