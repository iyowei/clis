/**
 * `@iyowei/fan-cli` 原生助手资产同步脚本:
 * 校验 `../fan/native/bin/fan-helper` 与 C 源码摘要一致后, 同步至 `packages/fan-cli/assets/bin/fan-helper` (`0755`),
 * 使 `@iyowei/fan-cli` 在 npm / Homebrew / 自更新离线安装时 100% 自包含、零 Python / Xcode CLT 外部依赖。
 */
import { chmodSync, copyFileSync, mkdirSync, rmSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { verifyNativeHelperIntegrity } from '../../fan/scripts/build-native.ts';

export const PACKAGE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '..',
);

export function syncFanCliAssets(
  cliPkgRoot: string = PACKAGE_ROOT,
  apiPkgRoot: string = resolve(cliPkgRoot, '../fan'),
): string {
  const nativeDir = join(apiPkgRoot, 'native');
  const verdict = verifyNativeHelperIntegrity(nativeDir);
  if (!verdict.ok) {
    throw new Error(`同步 fan-helper 失败: ${verdict.reason}`);
  }
  const srcBin = join(nativeDir, 'bin', 'fan-helper');
  const dstAssets = join(cliPkgRoot, 'assets');
  const dstBinDir = join(dstAssets, 'bin');
  const dstBin = join(dstBinDir, 'fan-helper');

  rmSync(dstAssets, { recursive: true, force: true });
  mkdirSync(dstBinDir, { recursive: true });
  copyFileSync(srcBin, dstBin);
  try {
    chmodSync(dstBin, 0o755);
  } catch {
    // Windows 不依赖 POSIX chmod 位
  }
  return dstBin;
}

if (import.meta.main) {
  const dst = syncFanCliAssets();
  process.stdout.write(`fan-cli 已同步原生助手至 ${dst}\n`);
}
