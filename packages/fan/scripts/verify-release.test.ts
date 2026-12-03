/**
 * `@iyowei/fan` 发布前置闸门单元测试。
 */
import { describe, expect, test } from 'bun:test';

import { existsSync } from 'node:fs';
import { join } from 'node:path';

import { readPackFiles } from '../../../scripts/lib/release-verify.ts';
import {
  PACKAGE_ROOT,
  PACK_FILES_EXPECTED,
  type VerifyFacts,
  judgeRelease,
  verifyRelease,
} from './verify-release.ts';

const SHA = 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855';
const HEAD = '0123456789abcdef0123456789abcdef01234567';

const cleanFacts = (): VerifyFacts => ({
  gitStatus: '',
  gitHead: HEAD,
  dist: {
    entryExists: true,
    entrySize: 64,
    entrySha256: SHA,
    manifestExists: true,
    manifest: {
      schemaVersion: 1,
      entry: 'index.js',
      entrySha256: SHA,
      commit: HEAD,
      dirty: false,
      builtAt: '2026-11-25T00:00:00.000Z',
    },
    manifestIssue: null,
  },
  dtsTsSpecifierHits: [],
  pack: { files: [...PACK_FILES_EXPECTED], issue: null },
});

describe('@iyowei/fan verify-release', () => {
  test('干净事实通过', () => {
    const out: string[] = [];
    const err: string[] = [];
    expect(
      verifyRelease(
        '/unused',
        { out: (l) => out.push(l), err: (l) => err.push(l) },
        cleanFacts(),
      ),
    ).toBe(0);
    expect(err).toEqual([]);
    expect(out[0]).toContain(HEAD.slice(0, 12));
  });

  test('d.ts 残留 .ts 或白名单漂移拒绝', () => {
    const dts = judgeRelease({
      ...cleanFacts(),
      dtsTsSpecifierHits: ['index.d.ts'],
    });
    expect(dts.ok).toBe(false);

    const extra = judgeRelease({
      ...cleanFacts(),
      pack: {
        files: [...PACK_FILES_EXPECTED, 'dist/extra-internal.d.ts'],
        issue: null,
      },
    });
    expect(extra.ok).toBe(false);
  });
});

const hasDist = existsSync(join(PACKAGE_ROOT, 'dist'));
const skipPackTest = process.env.CI_SKIP_PACK_TEST === '1';

describe('发行面白名单 · 真实 npm 对齐 (fan)', () => {
  test.skipIf(!hasDist || skipPackTest)(
    'pack 清单与 PACK_FILES_EXPECTED 一致',
    () => {
      const pack = readPackFiles(PACKAGE_ROOT);
      expect(pack.issue).toBeNull();
      const verdict = judgeRelease({ ...cleanFacts(), pack });
      expect(verdict.ok ? '' : verdict.reason).toBe('');
    },
    30_000,
  );
});
