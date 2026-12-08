/**
 * 发布产物身份契约与校验配置 (`@iyowei/watermark-cli`)。
 */
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type CliDistManifest,
  type GitFacts,
  writeCliDistManifest,
} from '../../../scripts/lib/release-cli.ts';
import type { VerifyProfile } from '../../../scripts/lib/release-verify.ts';

export type DistManifest = CliDistManifest;
export type { GitFacts };
export { writeCliDistManifest };

export const PACKAGE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '..',
);
export const PACK_FILES_EXPECTED: readonly string[] = [
  'LICENSE',
  'README.md',
  'README.zh-CN.md',
  'bin/watermark.mjs',
  'bin/bunfig.toml',
  'dist/cli.js',
  'dist/manifest.json',
  'package.json',
];
export const PROFILE: VerifyProfile = {
  entryFile: 'cli.js',
  manifestFile: 'manifest.json',
  shaField: 'cliSha256',
  schemaVersion: 1,
  packExpected: PACK_FILES_EXPECTED,
};
