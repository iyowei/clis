/**
 * `@iyowei/fan` 原生 macOS Universal Mach-O 助手 (`fan-helper`, `arm64 + x86_64`) 路径解析与完整性辅助:
 * - 从当前模块向上查找包根 (`package.json`), 优先命中发布资产 `assets/bin/fan-helper`,
 *   工作区源码直跑时回退 `native/bin/fan-helper`;
 * - 绝不读取不受信任环境变量覆写路径, 保证 `sudo` 提权边界封闭。
 */
import { createHash } from 'node:crypto';
import { existsSync, lstatSync, readFileSync } from 'node:fs';
import {
  dirname,
  isAbsolute,
  join,
  normalize,
  parse,
  resolve,
} from 'node:path';
import { fileURLToPath } from 'node:url';

import { FanError } from './errors.ts';
import { type FanLocale, loc } from './locale.ts';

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

const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);

function collectRawStateChain(statePath: string): {
  chain: string[];
  ancestors: Set<string>;
} {
  const splitParts = (tail: string): string[] =>
    tail.split(process.platform === 'win32' ? /[\\/]+/ : /\/+/);
  let prefix: string;
  let segments: string[];
  if (isAbsolute(statePath)) {
    const rawRoot = parse(statePath).root;
    prefix = normalize(rawRoot);
    segments = splitParts(statePath.slice(rawRoot.length));
  } else {
    const cwd = resolve('.');
    const rawRoot = parse(cwd).root;
    prefix = normalize(rawRoot);
    segments = [
      ...splitParts(cwd.slice(rawRoot.length)),
      ...splitParts(statePath),
    ];
  }

  const effective = segments.filter((p) => p !== '' && p !== '.');
  const chain: string[] = [];
  const seen = new Set<string>();
  const ancestors = new Set<string>();
  let cursor = prefix;
  for (let i = 0; i < effective.length; i += 1) {
    const part = effective[i]!;
    if (part === '..') {
      cursor = dirname(cursor);
      continue;
    }
    cursor = join(cursor, part);
    if (i < effective.length - 1) {
      ancestors.add(
        process.platform === 'win32' ? cursor.toLowerCase() : cursor,
      );
    }
    if (!seen.has(cursor)) {
      seen.add(cursor);
      chain.push(cursor);
    }
  }
  return { chain, ancestors };
}

/** 校验持久化状态路径及原始未折叠祖先链无符号链接 */
export function assertNoSymlinkPath(
  statePath: string,
  locale?: FanLocale,
): void {
  const absLeaf = resolve(statePath);
  const { chain, ancestors } = collectRawStateChain(statePath);
  for (const segment of chain) {
    const traversedAsDir = ancestors.has(
      process.platform === 'win32' ? segment.toLowerCase() : segment,
    );
    if (
      segment !== absLeaf &&
      process.platform === 'darwin' &&
      MACOS_SYS_ROOT_LINKS.has(segment)
    ) {
      continue;
    }
    let st;
    try {
      st = lstatSync(segment);
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (code === 'ENOENT' || code === 'ENOTDIR') continue;
      throw error;
    }
    if (st.isSymbolicLink()) {
      const isLeaf = segment === absLeaf;
      throw new FanError(
        'STATE_CORRUPT',
        isLeaf
          ? loc(
              locale,
              `持久化状态文件不得为符号链接: ${statePath}`,
              `Persisted state file must not be a symlink: ${statePath}`,
            )
          : loc(
              locale,
              `持久化路径或祖先目录不得为符号链接: ${segment}`,
              `Persisted state path or ancestor directory must not be a symlink: ${segment}`,
            ),
        {
          details: {
            reason: 'state_corrupt',
            path: segment,
            detail: isLeaf ? 'symlink' : 'symlink ancestor',
          },
        },
      );
    }
    if ((segment !== absLeaf || traversedAsDir) && !st.isDirectory()) {
      throw new FanError(
        'STATE_CORRUPT',
        loc(
          locale,
          `持久化路径祖先不是目录: ${segment}`,
          `Persisted state ancestor is not a directory: ${segment}`,
        ),
        {
          details: {
            reason: 'state_corrupt',
            path: segment,
            detail: 'not a directory',
          },
        },
      );
    }
  }
}
