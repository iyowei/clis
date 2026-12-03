/**
 * `@iyowei/fan` 原生 macOS Universal Mach-O 助手 (`fan-helper`, `arm64 + x86_64`) 路径解析与完整性辅助:
 * - 从当前模块向上查找包根 (`package.json`), 优先命中发布资产 `assets/bin/fan-helper`,
 *   工作区源码直跑时回退 `native/bin/fan-helper`;
 * - 绝不读取不受信任环境变量覆写路径, 保证 `sudo` 提权边界封闭。
 */
import { createHash } from 'node:crypto';
import { existsSync, lstatSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const FAN_HELPER_BIN_NAME = 'fan-helper';

const PACKAGED_HELPER_REL = join('assets', 'bin', FAN_HELPER_BIN_NAME);
const WORKSPACE_HELPER_REL = join('native', 'bin', FAN_HELPER_BIN_NAME);

/**
 * 解析随包分发的原生 `fan-helper` 绝对路径 (优先 `assets/bin/fan-helper`, 其次 `native/bin/fan-helper`)。
 */
export function resolveNativeHelperPath(
  moduleUrl: string | URL = import.meta.url,
  existsFn: (path: string) => boolean = existsSync,
): string {
  const startDir = dirname(fileURLToPath(moduleUrl));
  let cur = startDir;
  for (let depth = 0; depth < 6; depth += 1) {
    if (existsFn(join(cur, 'package.json'))) {
      const packaged = join(cur, PACKAGED_HELPER_REL);
      if (existsFn(packaged)) return packaged;
      const workspace = join(cur, WORKSPACE_HELPER_REL);
      if (existsFn(workspace)) return workspace;
    }
    const parent = dirname(cur);
    if (parent === cur) break;
    cur = parent;
  }
  return resolve(startDir, '..', PACKAGED_HELPER_REL);
}

/**
 * 安全读取普通非符号链接文件的 SHA-256 摘要 (缺失、符号链接或不可读时返回 `null`)。
 */
export function sha256FileSafe(
  filePath: string,
  existsFn: (path: string) => boolean = existsSync,
): string | null {
  try {
    if (!existsFn(filePath)) return null;
    const st = lstatSync(filePath);
    if (st.isSymbolicLink() || !st.isFile()) return null;
    return createHash('sha256').update(readFileSync(filePath)).digest('hex');
  } catch {
    return null;
  }
}
