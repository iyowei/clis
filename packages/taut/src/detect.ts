/**
 * 目标目录技术栈自动画像与安全文件遍历 (零软链逃逸、跨平台 POSIX 相对路径)。
 */
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { dirname, extname, join, relative, resolve } from 'node:path';

import type { TautStackId } from './types.ts';

const SKIP_DIRS = new Set([
  '.git',
  '.turbo',
  '.next',
  '.venv',
  'node_modules',
  'target',
  'dist',
  'build',
  'coverage',
  '.build',
]);

export interface ScannedFile {
  readonly absPath: string;
  readonly relPath: string;
  readonly ext: string;
  readonly mtimeMs: number;
}

export function toPosixRelPath(baseDir: string, absPath: string): string {
  return relative(baseDir, absPath).split('\\').join('/');
}

const DEFAULT_MAX_TEXT_BYTES = 4 * 1024 * 1024;

export function safeReadText(
  filePath: string,
  maxBytes: number = DEFAULT_MAX_TEXT_BYTES,
): string | null {
  try {
    const st = statSync(filePath);
    if (st.size > maxBytes) return null;
    return readFileSync(filePath, 'utf8');
  } catch {
    return null;
  }
}

export function walkProjectFiles(
  rootDir: string,
  options: {
    readonly extensions?: ReadonlySet<string>;
    readonly maxDepth?: number;
  } = {},
): ScannedFile[] {
  const results: ScannedFile[] = [];
  const maxDepth = options.maxDepth ?? 10;

  function visit(dir: string, depth: number): void {
    if (depth > maxDepth) return;
    let entries;
    try {
      entries = readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      if (entry.isSymbolicLink()) continue;
      if (entry.isDirectory()) {
        if (SKIP_DIRS.has(entry.name)) continue;
        visit(join(dir, entry.name), depth + 1);
        continue;
      }
      if (!entry.isFile()) continue;
      if (entry.name.endsWith('.modified') || entry.name.endsWith('.deleted')) {
        continue;
      }
      const ext = extname(entry.name).toLowerCase();
      if (options.extensions !== undefined && !options.extensions.has(ext)) {
        continue;
      }
      const absPath = join(dir, entry.name);
      let mtimeMs = 0;
      try {
        mtimeMs = statSync(absPath).mtimeMs;
      } catch {
        continue;
      }
      results.push({
        absPath,
        relPath: toPosixRelPath(rootDir, absPath),
        ext,
        mtimeMs,
      });
    }
  }

  visit(rootDir, 0);
  results.sort((a, b) => a.relPath.localeCompare(b.relPath));
  return results;
}

/** 向上查找 Rust workspace 根目录 (含 `[workspace]` 的 Cargo.toml) */
export function findRustWorkspaceRoot(startDir: string): string | null {
  let current = resolve(startDir);
  for (let i = 0; i < 6; i += 1) {
    const cargoPath = join(current, 'Cargo.toml');
    const text = safeReadText(cargoPath);
    if (text !== null && /^\s*\[workspace\]/m.test(text)) {
      return current;
    }
    const parent = dirname(current);
    if (parent === current) break;
    current = parent;
  }
  return null;
}

export function detectStacks(
  targetDir: string,
  platform: NodeJS.Platform = process.platform,
): TautStackId[] {
  const absDir = resolve(targetDir);
  const stacks: TautStackId[] = [];
  const add = (id: TautStackId): void => {
    if (!stacks.includes(id)) stacks.push(id);
  };

  const cargoText = safeReadText(join(absDir, 'Cargo.toml'));
  if (cargoText !== null) {
    add('rust');
  }

  const pkgText = safeReadText(join(absDir, 'package.json'));
  const hasBunLock =
    existsSync(join(absDir, 'bun.lock')) ||
    existsSync(join(absDir, 'bun.lockb')) ||
    existsSync(join(absDir, 'bunfig.toml'));
  if (hasBunLock) {
    add('ts-bun');
  }
  if (pkgText !== null) {
    try {
      const pkg = JSON.parse(pkgText) as {
        packageManager?: unknown;
        engines?: { bun?: unknown };
      };
      if (
        (typeof pkg.packageManager === 'string' &&
          pkg.packageManager.startsWith('bun@')) ||
        pkg.engines?.bun !== undefined
      ) {
        add('ts-bun');
      }
    } catch {
      // 忽略损坏 JSON
    }
    add('ts-node');
  }

  const swiftFiles = walkProjectFiles(absDir, {
    extensions: new Set(['.swift']),
    maxDepth: 4,
  });
  const hasPackageSwift = existsSync(join(absDir, 'Package.swift'));
  if (hasPackageSwift || swiftFiles.length > 0) {
    add('swift');
  }

  const buildRsText = safeReadText(join(absDir, 'build.rs')) ?? '';
  const hasMacosSignals =
    swiftFiles.length > 0 ||
    existsSync(join(absDir, 'macos')) ||
    /objc2|core-graphics|core-foundation|SwiftUI|xcrun/i.test(
      `${cargoText ?? ''}\n${buildRsText}`,
    );

  if (hasMacosSignals || (platform === 'darwin' && hasPackageSwift)) {
    add('macos-native');
  }

  return stacks;
}
