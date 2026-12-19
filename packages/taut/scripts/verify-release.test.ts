/**
 * `@iyowei/taut` 发布前置闸门单元测试与真实 `npm pack` 白名单对齐校验。
 */
import { describe, expect, test } from 'bun:test';

import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type ReleaseFacts,
  type VerifyProfile,
  judgePackFiles,
  judgeRelease,
  readDistState,
  readPackFiles,
} from '../../../scripts/lib/release-verify.ts';

const PACKAGE_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const PACK_FILES_EXPECTED: readonly string[] = [
  'CHANGELOG.md',
  'LICENSE',
  'README.md',
  'README.zh-CN.md',
  'dist/detect.d.ts',
  'dist/gate.d.ts',
  'dist/index.d.ts',
  'dist/index.js',
  'dist/manifest.json',
  'dist/probe-artifact.d.ts',
  'dist/probe-copy.d.ts',
  'dist/probe-dead-rust.d.ts',
  'dist/probe-dead.d.ts',
  'dist/probe-runtime.d.ts',
  'dist/probe-runtime-findings.d.ts',
  'dist/probe-runtime-metrics.d.ts',
  'dist/tools.d.ts',
  'dist/types.d.ts',
  'package.json',
];
const PROFILE: VerifyProfile = {
  entryFile: 'index.js',
  manifestFile: 'manifest.json',
  shaField: 'entrySha256',
  schemaVersion: 1,
  packExpected: PACK_FILES_EXPECTED,
};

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
      entry: 'index.js',
      entrySha256: SHA,
      commit: HEAD,
      dirty: false,
      builtAt: '2026-12-18T00:00:00.000Z',
    },
    manifestIssue: null,
  },
  pack: { files: [...PACK_FILES_EXPECTED], issue: null },
});

describe('@iyowei/taut verify-release', () => {
  test('干净事实放行, 泄漏 docs / src / test 或缺失产物时拒绝', () => {
    expect(judgeRelease(cleanFacts(), PROFILE).ok).toBe(true);
    expect(
      judgePackFiles(
        [...PACK_FILES_EXPECTED, 'docs/README.md'],
        PACK_FILES_EXPECTED,
      ).ok,
    ).toBe(false);
    expect(
      judgePackFiles(
        [...PACK_FILES_EXPECTED, 'src/index.ts'],
        PACK_FILES_EXPECTED,
      ).ok,
    ).toBe(false);
    expect(
      judgePackFiles(
        [...PACK_FILES_EXPECTED, 'dist/taut.test.d.ts'],
        PACK_FILES_EXPECTED,
      ).ok,
    ).toBe(false);
    expect(
      judgePackFiles(
        PACK_FILES_EXPECTED.filter((f) => f !== 'dist/index.js'),
        PACK_FILES_EXPECTED,
      ).ok,
    ).toBe(false);
  });
});

const hasDist = existsSync(join(PACKAGE_ROOT, 'dist'));
const skipPackTest = process.env.CI_SKIP_PACK_TEST === '1';

describe('发行面白名单 · 真实 npm 对齐 (taut)', () => {
  test.skipIf(!hasDist || skipPackTest)(
    'pack 清单与白名单一致且不泄漏 docs / src / test 文件',
    () => {
      const dist = readDistState(join(PACKAGE_ROOT, 'dist'), PROFILE);
      expect(dist.entryExists).toBe(true);
      expect(dist.manifestExists).toBe(true);

      const dtsFiles = readdirSync(join(PACKAGE_ROOT, 'dist')).filter((f) =>
        f.endsWith('.d.ts'),
      );
      for (const file of dtsFiles) {
        const content = readFileSync(join(PACKAGE_ROOT, 'dist', file), 'utf8');
        expect(content).not.toMatch(/from\s+['"]\.[^'"]+\.ts['"]/);
      }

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
