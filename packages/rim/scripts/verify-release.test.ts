/**
 * `@iyowei/rim` 发布前置闸门单元测试与真实 `npm pack` 白名单对齐校验。
 */
import { describe, expect, test } from 'bun:test';

import { existsSync } from 'node:fs';
import { join } from 'node:path';

import {
  judgePackFiles,
  readPackFiles,
} from '../../../scripts/lib/release-verify.ts';
import { PACKAGE_ROOT, PACK_FILES_EXPECTED } from './verify-release.ts';

const hasDist = existsSync(join(PACKAGE_ROOT, 'dist'));
const skipPackTest = process.env.CI_SKIP_PACK_TEST === '1';

describe('发行面白名单 · 真实 npm 对齐 (rim)', () => {
  test.skipIf(!hasDist || skipPackTest)(
    'pack 清单与 PACK_FILES_EXPECTED 一致且不泄漏 docs / src / test 文件',
    () => {
      const pack = readPackFiles(PACKAGE_ROOT);
      expect(pack.issue).toBeNull();
      const files = pack.files ?? [];
      expect(
        files.some((f) => f.startsWith('docs/') || f.startsWith('src/')),
      ).toBe(false);
      expect(files.some((f) => /\.test\./.test(f))).toBe(false);
      const verdict = judgePackFiles(files, PACK_FILES_EXPECTED);
      expect(verdict.ok ? '' : verdict.reason).toBe('');
    },
    60_000,
  );
});
