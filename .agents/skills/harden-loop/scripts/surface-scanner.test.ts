import { afterAll, describe, expect, test } from 'bun:test';

import {
  mkdirSync,
  mkdtempSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';

import { assertInsideRepo } from './fs-guard.ts';
import { parseLcovUncoveredBlocks } from './lcov-parser.ts';
import { scanAttackSurfaces } from './surface-scanner.ts';
import {
  buildDeterministicSlices,
  computeRippleFiles,
  inspectTarget,
} from './target-discovery.ts';

const created: string[] = [];

function makeWork(prefix: string): string {
  const d = mkdtempSync(join(tmpdir(), prefix));
  created.push(d);
  return d;
}

function writeText(absPath: string, content: string): void {
  mkdirSync(dirname(absPath), { recursive: true });
  writeFileSync(absPath, content, 'utf8');
}

afterAll(() => {
  for (const d of created) rmSync(d, { recursive: true, force: true });
});

describe('harden-loop 路径围栏与 LCOV 解析器', () => {
  test('assertInsideRepo 拦仓外相对软链、反斜杠穿越与盘符路径', () => {
    const work = makeWork('hl-fs-');
    const repo = join(work, 'repo');
    const outside = join(work, 'outside');
    mkdirSync(join(repo, 'a'), { recursive: true });
    mkdirSync(join(outside, 'sub'), { recursive: true });
    symlinkSync(join(outside, 'sub'), join(repo, 'a', 'ext'));
    symlinkSync('../evil', join(outside, 'sub', 'dangling'));

    expect(() => assertInsideRepo(repo, 'a/ext/dangling', '--target')).toThrow(
      /路径越界拒绝/,
    );
    expect(() =>
      assertInsideRepo(repo, 'a\\..\\..\\outside', '--target'),
    ).toThrow(/路径越界拒绝/);
    expect(() => assertInsideRepo(repo, 'C:\\Windows', '--target')).toThrow(
      /路径越界拒绝/,
    );
    expect(assertInsideRepo(repo, 'a\\ok', '--target')).toBe('a/ok');
  });

  test('parseLcovUncoveredBlocks 聚合 >=3 行零覆盖区间并按体量排序截断', () => {
    const lcov = [
      'TN:',
      'SF:/repo/pkg/src/core.ts',
      'DA:1,1',
      'DA:2,0',
      'DA:5,1',
      'DA:10,0',
      'DA:11,0',
      'DA:12,0',
      'DA:13,0',
      'DA:30,0',
      'DA:31,0',
      'DA:32,0',
      'DA:33,0',
      'DA:34,0',
      'DA:35,0',
      'end_of_record',
    ].join('\n');
    const parsed = parseLcovUncoveredBlocks(lcov, '/repo');
    const blocks = parsed.get('pkg/src/core.ts') ?? [];
    expect(blocks.length).toBe(2);
    expect(blocks[0]).toEqual({ startLine: 30, endLine: 35, zeroCount: 6 });
    expect(blocks[1]).toEqual({ startLine: 10, endLine: 13, zeroCount: 4 });

    // Windows 盘符大小写差异 (d:\repo vs D:\repo) 也能正确剥离根前缀
    const winLcov = [
      'SF:d:\\a\\clis\\pkg\\src\\win.ts',
      'DA:1,0',
      'DA:2,0',
      'DA:3,0',
      'end_of_record',
    ].join('\n');
    const winParsed = parseLcovUncoveredBlocks(winLcov, 'D:\\a\\clis');
    expect(winParsed.get('pkg/src/win.ts')).toEqual([
      { startLine: 1, endLine: 3, zeroCount: 3 },
    ]);
  });
});

describe('harden-loop 切片机、涟漪扩展与 8 类攻击面扫描', () => {
  test('自动识别 skill/CLI 风险面 (JSON.parse / silent catch / path / redline / doc drift / CLI fuzz) 并计算 1 跳涟漪', () => {
    const work = makeWork('hl-scan-');
    const repo = join(work, 'repo');
    const target = 'skills/demo';

    writeText(join(repo, target, 'SKILL.md'), '# demo\nonly mentions scan\n');
    writeText(
      join(repo, target, 'scripts/cli-contract.ts'),
      `export const CLI_COMMAND_SPECS = {\n  scan: { required: [], optional: [], summary: 's' },\n  secret: { required: [], optional: [], summary: 'x' },\n};\n`,
    );
    writeText(
      join(repo, target, 'scripts/helper.ts'),
      [
        "import { existsSync, readdirSync, rmSync } from 'node:fs';",
        "import { spawnSync } from 'node:child_process';",
        'export function risky(raw: string, dir: string): unknown {',
        '  const h = process.env.HOME ?? process.env.USERPROFILE;',
        '  const parsed = JSON.parse(raw);',
        '  if (existsSync(dir)) {',
        '    readdirSync(dir);',
        '  }',
        '  try { rmSync(dir); } catch { return null; }',
        "  spawnSync('npm', ['--version']);",
        '  return { h, parsed };',
        '}',
      ].join('\n'),
    );
    writeText(
      join(repo, target, 'scripts/cli.ts'),
      [
        "import { risky } from './helper.ts';",
        'if (import.meta.main) {',
        '  const arg = process.argv[2];',
        '  if (arg === "--help") process.exit(2);',
        '  throw new TypeError("boom");',
        '}',
        'export { risky };',
      ].join('\n'),
    );
    writeText(
      join(repo, target, 'scripts/cli.test.ts'),
      [
        "import { spawnSync } from 'node:child_process';",
        "import { test, expect } from 'bun:test';",
        "test('bare spawn', () => {",
        '  expect(typeof spawnSync).toBe("function");',
        '});',
      ].join('\n'),
    );

    const info = inspectTarget(repo, target);
    expect(info.meta.kind).toBe('skill');
    expect(info.meta.cliEntryRel).toBe(`${target}/scripts/cli.ts`);

    const slices = buildDeterministicSlices(
      repo,
      info.prodFiles,
      info.testFiles,
      info.contractFiles,
    );
    expect(slices.length).toBeGreaterThanOrEqual(1);

    const ripple = computeRippleFiles(
      repo,
      [...info.prodFiles, ...info.testFiles],
      [`${target}/scripts/helper.ts`],
    );
    expect(ripple).toContain(`${target}/scripts/cli.ts`);

    const surfaces = scanAttackSurfaces(info.meta, slices, info.allFiles, {
      includeCoverage: false,
      includeCliFuzz: true,
    });
    const categories = new Set(surfaces.map((s) => s.category));
    expect(categories.has('UNGUARDED_JSON_PARSE')).toBe(true);
    expect(categories.has('SILENT_CATCH')).toBe(true);
    expect(categories.has('PATH_SYMLINK_BOUNDARY')).toBe(true);
    expect(categories.has('UNCHECKED_FS_TYPE')).toBe(true);
    expect(categories.has('CROSS_PLATFORM_REDLINE')).toBe(true);
    expect(categories.has('DOC_CONTRACT_DRIFT')).toBe(true);
    expect(categories.has('CLI_FUZZ_ANOMALY')).toBe(true);
  }, 30_000);

  test('多行 spawnSync (含完整 timeout/stdio) 与正则/字符串内的 JSON.parse 字面量不误报', () => {
    const work = makeWork('hl-nofp-');
    const repo = join(work, 'repo');
    const target = 'pkg/clean';
    writeText(
      join(repo, target, 'src/clean.ts'),
      [
        "import { spawnSync } from 'node:child_process';",
        'export const RE = /JSON\\.parse\\(/;',
        'export const HINT = "JSON.parse(raw)";',
        'export function runLong(): number | null {',
        '  const res = spawnSync(',
        "    'bun',",
        '    [',
        "      'test',",
        "      '--coverage',",
        "      '--coverage-reporter=lcov',",
        "      '--a',",
        "      '--b',",
        "      '--c',",
        "      '--d',",
        "      '--e',",
        "      '--f',",
        '    ],',
        '    {',
        '      timeout: 30_000,',
        "      stdio: ['ignore', 'pipe', 'pipe'],",
        '    },',
        '  );',
        '  return res.status;',
        '}',
      ].join('\n'),
    );
    const info = inspectTarget(repo, target);
    const slices = buildDeterministicSlices(
      repo,
      info.prodFiles,
      info.testFiles,
      info.contractFiles,
    );
    const surfaces = scanAttackSurfaces(info.meta, slices, info.allFiles, {
      includeCoverage: false,
      includeCliFuzz: false,
    });
    expect(surfaces.some((s) => s.category === 'UNGUARDED_JSON_PARSE')).toBe(
      false,
    );
    expect(surfaces.some((s) => s.category === 'CROSS_PLATFORM_REDLINE')).toBe(
      false,
    );
  });
});
