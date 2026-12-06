/**
 * 发布前自证闸门入口 (`@iyowei/site-gate-cli`): 校验 git 干净态、`dist/cli.js` SHA-256 与 `npm pack` 白名单。
 */
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { runVerifyReleaseCli } from '../../../scripts/lib/release-cli.ts';
import { PACKAGE_ROOT, PROFILE } from './release-artifact.ts';

const isDirectEntry =
  process.argv[1] !== undefined &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isDirectEntry) {
  process.exitCode = runVerifyReleaseCli(PACKAGE_ROOT, PROFILE);
}
