/**
 * 构建后产物清单写入入口 (`@iyowei/watermark-cli`): 生成 `dist/manifest.json`。
 */
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { runWriteDistManifestCli } from '../../../scripts/lib/release-cli.ts';
import { PACKAGE_ROOT, PROFILE } from './release-artifact.ts';

const isDirectEntry =
  process.argv[1] !== undefined &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isDirectEntry) {
  process.exitCode = runWriteDistManifestCli(PACKAGE_ROOT, PROFILE);
}
