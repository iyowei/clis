/**
 * `@iyowei/rim-cli` 发布前置闸门单元测试与真实 `npm pack` 白名单对齐校验。
 */
import { describe, expect, test } from 'bun:test';

import { existsSync } from 'node:fs';
import { join } from 'node:path';

import {
  type ReleaseFacts,
  judgePackFiles,
  judgeRelease,
  readDistState,
  readPackFiles,
} from '../../../scripts/lib/release-verify.ts';
import {
  PACKAGE_ROOT,
  PACK_FILES_EXPECTED,
  PROFILE,
} from './release-artifact.ts';

const SHA = 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855';
const HEAD = '0123456789abcdef0123456789abcdef01234567';

const cleanFacts = (): ReleaseFacts => ({
  gitStatus: '',
  gitHead: HEAD,
  dist: {
    entryExists: true,
    entrySize: 64,
    entrySha256: SHA,
    manifestExists: true,
    manifest: {
      schemaVersion: 1,
      cliSha256: SHA,
      commit: HEAD,
      dirty: false,
      builtAt: '2026-12-20T00:00:00.000Z',
    },
    manifestIssue: null,
  },
  pack: { files: [...PACK_FILES_EXPECTED], issue: null },
});

describe('@iyowei/rim-cli verify-release', () => {
  test('干净事实放行, 混入壳脚本或 docs / src / test 时拒绝', () => {
    expect(judgeRelease(cleanFacts(), PROFILE).ok).toBe(true);
    expect(
      judgePackFiles([...PACK_FILES_EXPECTED, 'bin/rim'], PACK_FILES_EXPECTED)
        .ok,
    ).toBe(false);
    expect(
      judgePackFiles(
        [...PACK_FILES_EXPECTED, 'docs/README.md'],
        PACK_FILES_EXPECTED,
      ).ok,
    ).toBe(false);
    expect(
      judgePackFiles(
        [...PACK_FILES_EXPECTED, 'src/cli.ts'],
        PACK_FILES_EXPECTED,
      ).ok,
    ).toBe(false);
    expect(
      judgePackFiles(
        PACK_FILES_EXPECTED.filter((f) => f !== 'dist/cli.js'),
        PACK_FILES_EXPECTED,
      ).ok,
    ).toBe(false);
  });
});

const hasDist = existsSync(join(PACKAGE_ROOT, 'dist'));
const skipPackTest = process.env.CI_SKIP_PACK_TEST === '1';

describe('发行面白名单 · 真实 npm 对齐 (rim-cli)', () => {
  test.skipIf(!hasDist || skipPackTest)(
    'pack 清单与 PACK_FILES_EXPECTED 一致且不泄漏 docs / src / test 文件',
    () => {
      const dist = readDistState(join(PACKAGE_ROOT, 'dist'), PROFILE);
      expect(dist.entryExists).toBe(true);
      expect(dist.manifestExists).toBe(true);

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
