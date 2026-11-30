/**
 * LCOV 测试覆盖率采集与零命中连续区间解析器 (供 surface-scanner 消费)。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { withTempIsolatedHome } from './fs-guard.ts';

export interface UncoveredBlock {
  startLine: number;
  endLine: number;
  zeroCount: number;
}

/** 解析 LCOV 文本, 按文件聚合长度 >= 3 的连续零覆盖行区间 (每个文件最多取前 3 大块防噪音) */
export function parseLcovUncoveredBlocks(
  lcovText: string,
  repoRoot: string,
): Map<string, UncoveredBlock[]> {
  const byFile = new Map<string, number[]>();
  let currentFile = '';

  for (const rawLine of lcovText.split('\n')) {
    const line = rawLine.trim();
    if (line.startsWith('SF:')) {
      const rawPath = line.slice(3).replaceAll('\\', '/');
      const normRoot = `${repoRoot.replaceAll('\\', '/').replace(/\/+$/, '')}/`;
      const isWinRoot = /^[a-zA-Z]:\//.test(normRoot);
      const hasRootPrefix = isWinRoot
        ? rawPath.slice(0, normRoot.length).toLowerCase() ===
          normRoot.toLowerCase()
        : rawPath.startsWith(normRoot);
      currentFile = hasRootPrefix
        ? rawPath.slice(normRoot.length)
        : rawPath.replace(/^\.\//, '');
      if (!byFile.has(currentFile)) byFile.set(currentFile, []);
    } else if (line.startsWith('DA:') && currentFile !== '') {
      const parts = line.slice(3).split(',');
      const lineNo = Number.parseInt(parts[0] ?? '', 10);
      const hits = Number.parseInt(parts[1] ?? '', 10);
      if (Number.isFinite(lineNo) && hits === 0) {
        byFile.get(currentFile)!.push(lineNo);
      }
    } else if (line === 'end_of_record') {
      currentFile = '';
    }
  }

  const result = new Map<string, UncoveredBlock[]>();
  for (const [file, zeros] of byFile.entries()) {
    if (zeros.length === 0) continue;
    const sorted = [...new Set(zeros)].sort((a, b) => a - b);
    const blocks: UncoveredBlock[] = [];
    let start = sorted[0]!;
    let prev = sorted[0]!;
    let count = 1;
    for (let i = 1; i < sorted.length; i += 1) {
      const cur = sorted[i]!;
      if (cur <= prev + 2) {
        prev = cur;
        count += 1;
      } else {
        if (count >= 3) {
          blocks.push({ startLine: start, endLine: prev, zeroCount: count });
        }
        start = cur;
        prev = cur;
        count = 1;
      }
    }
    if (count >= 3) {
      blocks.push({ startLine: start, endLine: prev, zeroCount: count });
    }
    blocks.sort(
      (a, b) => b.zeroCount - a.zeroCount || a.startLine - b.startLine,
    );
    if (blocks.length > 0) result.set(file, blocks.slice(0, 3));
  }
  return result;
}

export function collectLcovCoverage(
  repoRoot: string,
  targetRel: string,
): Map<string, UncoveredBlock[]> {
  return withTempIsolatedHome('harden-cov-', (home, env) => {
    const covDir = join(home, 'lcov');
    const res = spawnSync(
      'bun',
      [
        'test',
        '--coverage',
        '--coverage-reporter=lcov',
        `--coverage-dir=${covDir}`,
        `./${targetRel}`,
      ],
      {
        cwd: repoRoot,
        encoding: 'utf8',
        env,
        timeout: 60_000,
        stdio: ['ignore', 'pipe', 'pipe'],
      },
    );
    const lcovPath = join(covDir, 'lcov.info');
    if (res.status === null || !existsSync(lcovPath)) return new Map();
    return parseLcovUncoveredBlocks(readFileSync(lcovPath, 'utf8'), repoRoot);
  });
}
