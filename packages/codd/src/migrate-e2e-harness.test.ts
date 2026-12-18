/**
 * `codd migrate` 端到端夹具纯函数自检。
 */
import { describe, expect, test } from 'bun:test';

import { parseDotEnvText } from './migrate-e2e-harness.ts';

describe('migrate E2E 夹具纯函数自检', () => {
  test('parseDotEnvText 忽略注释与空行并保留值内等号', () => {
    expect(parseDotEnvText('# comment\n\nA=1\nB=x=y\n')).toEqual({
      A: '1',
      B: 'x=y',
    });
  });
});
