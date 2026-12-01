import { afterAll, describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';

import { scanWorkspace } from './analyzer.ts';
import { tokenizeSource } from './lexer.ts';
import { parseNpmPackJson, verifyNpmPackDryRun } from './pack-verify.ts';
import { lintExtractedPackage } from './package-lint.ts';
import { lintReabsorbedTarget } from './reabsorb-lint.ts';
import { evaluateRustReadiness } from './rust-readiness.ts';
import { buildExtractSummary } from './summary.ts';
import { findFunctionBodyStart } from './syntax-helpers.ts';
import { analyzeSourceFile } from './tokenizer.ts';
import { buildWorkspaceGraph } from './workspace-graph.ts';

const tmpRoots: string[] = [];

function makeSandboxRepo(files: Record<string, unknown>): string {
  const dir = mkdtempSync(join(tmpdir(), 'extract-hl2-repo-'));
  tmpRoots.push(dir);
  for (const [rel, content] of Object.entries(files)) {
    const abs = join(dir, rel);
    mkdirSync(dirname(abs), { recursive: true });
    writeFileSync(
      abs,
      typeof content === 'string' ? content : JSON.stringify(content, null, 2),
      'utf8',
    );
  }
  return dir;
}

afterAll(() => {
  for (const dir of tmpRoots) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 30_000);

describe('Harden-Loop Slice 4 回归测试 [HL-R4]', () => {
  test('[HL-R4-1] package-lint 拦截 template-manifest 前缀子串误放行, 且 verifyPack 在隔离环境回退 bun pm pack 并检出缺失 .d.ts', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'hl-r4-pack',
        private: true,
        workspaces: { packages: ['packages/*'] },
      },
      'tsconfig.json':
        '{\n  /* block comment\n     "paths": { "@hl/fake": ["x"] }\n  */\n  "compilerOptions": {\n    "paths": { "@hl/cli": ["./packages/cli/src/index.ts"] }\n  }\n}\n',
      'packages/create-clis/scripts/template-manifest.ts':
        "export const TEMPLATE_MANIFEST = ['packages/cli-i18n/'];\n",
      'node_modules/@hl/cli/package.json': { name: '@hl/cli' },
      'packages/cli/package.json': {
        name: '@hl/cli',
        version: '1.0.0',
        private: true,
        clisRole: 'shared-lib',
        type: 'module',
        sideEffects: false,
        files: ['dist'],
        main: './dist/index.js',
        types: './dist/index.d.ts',
        exports: {
          '.': { types: './dist/index.d.ts', default: './dist/index.js' },
        },
        scripts: { build: 'echo ok', typecheck: 'echo ok', test: 'echo ok' },
      },
      'packages/cli/tsconfig.build.json': {
        compilerOptions: { paths: {}, noEmitOnError: true },
      },
      'packages/cli/README.md': '# @hl/cli\nPure utility.\n',
      'packages/cli/src/index.ts': 'export const x = 1;\n',
      'packages/cli/src/index.test.ts': 'export {};\n',
      'packages/cli/dist/index.js': 'export const x = 1;\n',
      'packages/cli/dist/index.d.ts': 'export declare const x: number;\n',
    });

    const graph = buildWorkspaceGraph(repo);
    const prefixMiss = lintExtractedPackage(repo, graph, 'packages/cli', {
      verifyPack: true,
    });
    expect(prefixMiss.passed).toBe(false);
    expect(
      prefixMiss.violations.some((v) =>
        v.includes('template-manifest.ts 尚未登记 packages/cli/'),
      ),
    ).toBe(true);
    expect(
      prefixMiss.violations.some((v) => v.includes('pack --dry-run')),
    ).toBe(false);

    writeFileSync(
      join(repo, 'packages/create-clis/scripts/template-manifest.ts'),
      "export const TEMPLATE_MANIFEST = ['packages/cli-i18n/', 'packages/cli/'];\n",
      'utf8',
    );
    const fullOk = lintExtractedPackage(repo, graph, 'packages/cli', {
      verifyPack: true,
    });
    expect(fullOk).toEqual({ passed: true, violations: [] });

    rmSync(join(repo, 'packages/cli/dist/index.d.ts'));
    const missingDts = lintExtractedPackage(repo, graph, 'packages/cli', {
      verifyPack: true,
    });
    expect(missingDts.passed).toBe(false);
    expect(missingDts.violations.some((v) => v.includes('dist/*.d.ts'))).toBe(
      true,
    );
  }, 30_000);

  test('[HL-R4-2] symbol-extractors 正确提取生成器函数表达式与带返回类型箭头函数; reabsorb-lint/rust-readiness/summary 边界路径覆盖', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'hl-r4-sym',
        private: true,
        workspaces: { packages: ['packages/app', 'packages/old'] },
      },
      'packages/app/package.json': {
        name: '@hl/app',
        bin: { app: 'bin/a.mjs' },
      },
      'packages/app/src/cli.ts':
        "import { run } from './mod/index.ts';\nexport const out = run();\n",
      'packages/app/src/mod/index.ts':
        "import data from '../../assets/missing.json';\nexport function run(): number {\n  const a = 1;\n  const b = a + 2;\n  const c = b + 3;\n  return c + Number(Boolean(data));\n}\n",
      'packages/app/src/mod/index.test.ts': 'export {};\n',
      'packages/app/src/low.ts':
        'export function bad(x: any): any {\n  const m: Record<string, any> = {};\n  if (typeof x === "string") throw new Error(eval(x));\n  return new Function("return 1")() + Object.keys(m).length;\n}\n',
    });

    const graph = buildWorkspaceGraph(repo);
    const dummyPkg = graph.packages[0]!;
    const symSrc = [
      'export const fnExpr = function named(a: number, b: number): number {',
      '  const s = a + b;',
      '  if (s > 0) return s;',
      '  return 0;',
      '};',
      'export const genExpr = function* (xs: number[]): Generator<number> {',
      '  for (const x of xs) { if (x > 0) yield x; }',
      '};',
      'export const arrowBlock = (a: string, b: number): string => {',
      '  const clean = a.trim();',
      '  if (clean.length > b) return clean.slice(0, b);',
      '  return clean;',
      '};',
      'export const arrowExpr = (a: string, b: number): string =>',
      '  a.trim().slice(0, b);',
      'export function hasStmtRet(): () => { a: number } {',
      '  const v = 1;',
      '  return () => ({ a: v });',
      '}',
    ].join('\n');
    const analyzed = analyzeSourceFile(
      dummyPkg,
      'packages/app/src/s.ts',
      symSrc,
    );
    const names = analyzed.symbols.map((s) => s.name);
    expect(names).toContain('fnExpr');
    expect(names).toContain('genExpr');
    expect(names).not.toContain('default');
    expect(names).toContain('arrowBlock');
    expect(names).toContain('arrowExpr');

    const rrIdx = evaluateRustReadiness(
      tokenizeSource('interface Dict { [k: string]: unknown }'),
      ['pure'],
      true,
      false,
    );
    expect(rrIdx.hazards).toContain('unbounded-record');
    const rrTypeAny = evaluateRustReadiness(
      tokenizeSource('type Anything = any;'),
      ['pure'],
      true,
      false,
    );
    expect(rrTypeAny.hazards).toContain('any-type');

    const rMissing = lintReabsorbedTarget(
      repo,
      graph,
      '@hl/old',
      'packages/old',
      {
        intoPath: 'packages/app/src/nope',
      },
    );
    expect(rMissing.violations.some((v) => v.includes('workspaces'))).toBe(
      true,
    );
    expect(rMissing.violations.some((v) => v.includes('不存在'))).toBe(true);

    const rEscape = lintReabsorbedTarget(
      repo,
      graph,
      '@hl/old',
      'packages/old',
      {
        intoPath: 'packages/app/src/mod',
      },
    );
    expect(rEscape.violations.some((v) => v.includes('反向耦合逃逸'))).toBe(
      true,
    );

    const seedLedger = {
      schemaVersion: 1 as const,
      roundsExecuted: 2,
      records: [
        {
          fingerprint: 'fp1',
          status: 'accepted' as const,
          packageName: '@hl/lib1',
          reason: 'ok',
          memberDigests: {},
          distinctDomains: 2,
          recordedAt: new Date().toISOString(),
        },
        {
          fingerprint: 'fp2',
          status: 'reabsorbed' as const,
          packageName: '@hl/old',
          reason: 'retired',
          memberDigests: {},
          distinctDomains: 1,
          recordedAt: new Date().toISOString(),
        },
      ],
    };
    const sum = buildExtractSummary(
      scanWorkspace(repo, seedLedger),
      seedLedger,
    );
    expect(sum.extractedPackages).toHaveLength(1);
    expect(sum.reabsorbedPackages).toHaveLength(1);
    expect(sum.rustReadinessAlerts.length).toBeGreaterThan(0);
  });
});

describe('Harden-Loop Slice 5 回归测试 [HL-R5]', () => {
  test('[HL-R5-1] buildWorkspaceGraph 拦截工作区重复包名与损坏清单; 覆盖副作用 import 与关键词属性返回类型定位', () => {
    const dupRepo = makeSandboxRepo({
      'package.json': {
        name: 'hl-r5-dup',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/one/package.json': { name: '@hl/same', bin: { a: 'a.js' } },
      'packages/two/package.json': { name: '@hl/same', private: true },
    });
    expect(() => buildWorkspaceGraph(dupRepo)).toThrow(/重复包名.*@hl\/same/);

    const badRepo = makeSandboxRepo({
      'package.json': '{ invalid',
    });
    expect(() => buildWorkspaceGraph(badRepo)).toThrow(
      /package\.json 解析失败/,
    );

    const fnToks = tokenizeSource(
      'export function buildCfg(x: number): { default: string; ok: boolean } { return { default: String(x), ok: true }; }',
    );
    const closeParen = fnToks.findIndex((t) => t.value === ')');
    const bodyIdx = findFunctionBodyStart(fnToks, closeParen);
    expect(fnToks[bodyIdx]?.value).toBe('{');
    expect(fnToks[bodyIdx + 1]?.value).toBe('return');

    const dummyPkg = {
      name: '@hl/a',
      dir: 'packages/a',
      language: 'ts-bun' as const,
      kind: 'cli' as const,
      layer: 'cli' as const,
      domainId: 'domain:packages/a',
      isPrivate: true,
      hasBin: true,
      internalDeps: [],
      externalDeps: [],
    };
    const sideRes = analyzeSourceFile(
      dummyPkg,
      'packages/a/src/side.ts',
      "import './poly1.ts';\nimport './poly2.ts'\nexport function afterSide(n: number): number { return n + 1; }\n",
    );
    expect(sideRes.relativeImports).toEqual(['./poly1.ts', './poly2.ts']);
    expect(sideRes.symbols.map((s) => s.name)).toEqual(['afterSide']);
  });
});

describe('Harden-Loop Round 10 Slice 4 加固测试 [HL-R10]', () => {
  test('[HL-R10-1] semi:false 下 declare const / 缺失初始化式的 const 不得吞并后续导出箭头函数', () => {
    const dummyPkg = {
      name: '@hl/r10',
      dir: 'packages/r10',
      language: 'ts-bun' as const,
      kind: 'cli' as const,
      layer: 'cli' as const,
      domainId: 'domain:packages/r10',
      isPrivate: true,
      hasBin: true,
      internalDeps: [],
      externalDeps: [],
    };
    const code = [
      'declare const __VERSION__: string',
      'export declare const __BUILD_META__: { tag: string }',
      'export const computeHash = (input: string): string => {',
      '  const clean = input.trim()',
      '  return clean.toLowerCase()',
      '}',
      'const orphanTyped: Record<string, (v: number) => string>',
      'export const formatLabel = (raw: string): string => {',
      '  return raw.trim()',
      '}',
    ].join('\n');
    const res = analyzeSourceFile(dummyPkg, 'packages/r10/src/a.ts', code);
    expect(res.symbols.map((s) => `${s.name}:${s.exported}`)).toEqual([
      'computeHash:true',
      'formatLabel:true',
    ]);
  });

  test('[HL-R10-2] pack-verify 规范化 Windows 反斜杠、容错异常 npm JSON 并保留双通道错误诊断', () => {
    const winParsed = parseNpmPackJson(
      JSON.stringify([
        {
          files: [
            { path: '.\\dist\\index.js' },
            { path: 'dist\\index.d.ts' },
            { path: 'package.json' },
          ],
        },
      ]),
    );
    expect(winParsed).toEqual({
      files: ['dist/index.js', 'dist/index.d.ts', 'package.json'],
    });
    expect(parseNpmPackJson('not-json').files).toBeNull();
    expect(parseNpmPackJson('[]').files).toBeNull();
    expect(parseNpmPackJson('[{}]').files).toBeNull();

    const brokenPkg = makeSandboxRepo({
      'package.json': '{ invalid json',
    });
    const badViolations: string[] = [];
    verifyNpmPackDryRun(brokenPkg, 'packages/broken', badViolations);
    expect(badViolations).toHaveLength(1);
    expect(badViolations[0]).toContain('npm:');
    expect(badViolations[0]).toContain('bun:');
    expect(badViolations[0]!.endsWith(': ')).toBe(false);

    const validPkg = makeSandboxRepo({
      'package.json': {
        name: '@hl/r10-valid',
        version: '0.1.0',
        files: ['dist'],
      },
      'dist/index.js': 'export const ok = 1;\n',
      'dist/index.d.ts': 'export declare const ok: number;\n',
    });
    const okViolations: string[] = [];
    verifyNpmPackDryRun(validPkg, 'packages/valid', okViolations);
    expect(okViolations).toEqual([]);
  }, 30_000);
});

describe('Harden-Loop Round 11 Slice 5 加固测试 [HL-R11]', () => {
  test('[HL-R11-1] findFunctionBodyStart 在 semi:false 下遇到 declare function 与函数重载不跨行吞并后续函数, 且保留多行 import() 返回类型', () => {
    const dummyPkg = {
      name: '@hl/r11',
      dir: 'packages/r11',
      language: 'ts-bun' as const,
      kind: 'cli' as const,
      layer: 'cli' as const,
      domainId: 'domain:packages/r11',
      isPrivate: true,
      hasBin: true,
      internalDeps: [],
      externalDeps: [],
    };
    const declareCode = [
      'declare function nativeCheck(x: string): boolean',
      'export function realHelper(input: string, trim: boolean): string {',
      '  const out = trim ? input.trim() : input',
      '  return out.toLowerCase()',
      '}',
    ].join('\n');
    const declareRes = analyzeSourceFile(
      dummyPkg,
      'packages/r11/src/a.ts',
      declareCode,
    );
    expect(
      declareRes.symbols.map((s) => `${s.name}:${s.exported}:${s.paramCount}`),
    ).toEqual(['realHelper:true:2']);

    const overloadCode = [
      'export function formatId(x: string): { ok: boolean }',
      'export function formatId(x: number, pad: number): { ok: boolean }',
      'export function formatId(x: string | number, pad = 0): { ok: boolean } {',
      '  const s = String(x).padStart(pad, "0")',
      '  return { ok: s.length > 0 }',
      '}',
    ].join('\n');
    const overloadRes = analyzeSourceFile(
      dummyPkg,
      'packages/r11/src/b.ts',
      overloadCode,
    );
    expect(overloadRes.symbols).toHaveLength(1);
    expect(overloadRes.symbols[0]?.name).toBe('formatId');
    expect(overloadRes.symbols[0]?.paramCount).toBe(2);
    expect(overloadRes.symbols[0]?.startLine).toBe(3);

    const importTypeCode = [
      'export function loadCfg(path: string):',
      "  import('./cfg.ts').AppConfig {",
      '  return { path } as unknown as import("./cfg.ts").AppConfig',
      '}',
    ].join('\n');
    const importTypeRes = analyzeSourceFile(
      dummyPkg,
      'packages/r11/src/c.ts',
      importTypeCode,
    );
    expect(importTypeRes.symbols.map((s) => s.name)).toEqual(['loadCfg']);
  });
});
