/**
 * `@iyowei/doze-cli` 发布前置闸门单元测试与真实 `npm pack` 白名单对齐校验。
 */
import { describe, expect, test } from 'bun:test';

import { existsSync } from 'node:fs';
import { join } from 'node:path';

import {
  PACKAGE_ROOT,
  PACK_FILES_EXPECTED,
  type VerifyFacts,
  judgePackFiles,
  judgeRelease,
  readPackFiles,
} from './release-artifact.ts';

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
      entry: 'cli.js',
      cliSha256: SHA,
      commit: HEAD,
      dirty: false,
      builtAt: '2026-12-06T00:00:00.000Z',
    },
    manifestIssue: null,
  },
  pack: { files: [...PACK_FILES_EXPECTED], issue: null },
});

describe('@iyowei/doze-cli verify-release', () => {
  test('干净事实通过, 混入壳脚本或多余文件时拒绝', () => {
    expect(judgeRelease(cleanFacts()).ok).toBe(true);
    expect(judgePackFiles([...PACK_FILES_EXPECTED, 'bin/doze']).ok).toBe(false);
    expect(judgePackFiles([...PACK_FILES_EXPECTED, 'bin/doze.cmd']).ok).toBe(
      false,
    );
  });
});

const hasDist = existsSync(join(PACKAGE_ROOT, 'dist'));
const skipPackTest = process.env.CI_SKIP_PACK_TEST === '1';

describe('发行面白名单 · 真实 npm 对齐 (doze-cli)', () => {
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
