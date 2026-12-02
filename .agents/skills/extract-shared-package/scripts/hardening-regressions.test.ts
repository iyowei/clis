import { afterAll, describe, expect, test } from 'bun:test';

import { mkdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

import { deriveDomainLeakTerms } from './domain-terms.ts';
import { evaluateEssenceProposal } from './essence-gate.ts';
import {
  assertInsideRepo,
  resolveRelativeModuleTarget,
  walkPackageSourceFiles,
} from './fs-utils.ts';
import { extractImports, extractModuleSpecifiers } from './import-parser.ts';
import { tokenizeSource } from './lexer.ts';
import { analyzeSourceFile } from './tokenizer.ts';
import type { WorkspacePackageNode } from './types.ts';
import {
  buildWorkspaceGraph,
  simulateNewLibraryExtraction,
} from './workspace-graph.ts';

const tmpRoots: string[] = [];

function makeSandboxRepo(files: Record<string, unknown>): string {
  const home =
    process.env.HOME?.trim() || process.env.USERPROFILE?.trim() || '.';
  const dir = join(
    home,
    'tmp',
    `extract-harden-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
  );
  mkdirSync(dir, { recursive: true });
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
});

describe('Slice 1 词法/导入/符号与 Rust 评分加固回归测试', () => {
  const dummyPkg: WorkspacePackageNode = {
    name: '@rb/s1',
    dir: 'packages/s1',
    language: 'ts-bun',
    kind: 'cli',
    layer: 'cli',
    domainId: 'domain:packages/s1',
    isPrivate: true,
    hasBin: true,
    internalDeps: [],
    externalDeps: [],
  };

  test('[R1-1] import.meta 不吞后续代码、默认+inline-type 导入不被误判为纯类型、动态模板/方法调用 import 精确解析', () => {
    const src = `
import defaultVal, { type OnlyType } from './mixed'
import { type } from './value-named-type'
import { type as typeAlias } from './value-aliased-type'
import { type type as actualType } from './real-inline-type'
export { helper } from '@scope/reexported-pkg'
const url = import.meta.url
if (import.meta.main) {
  runNow(url)
}
export async function loadLazy(name: string): Promise<unknown> {
  const fsMod = await import('node:fs/promises')
  const staticTpl = await import(\`../secret.ts\`)
  const dynamicTpl = await import(\`./plugins/\${name}.ts\`)
  const fakeMethod = loader.import('./not-dynamic')
  return [defaultVal, type, typeAlias, fsMod, staticTpl, dynamicTpl, fakeMethod]
}
    `;
    const tokens = tokenizeSource(src);
    const imports = extractImports(tokens);
    expect(imports.find((i) => i.specifier === './mixed')?.isTypeOnly).toBe(
      false,
    );
    expect(
      imports.find((i) => i.specifier === './value-named-type')?.isTypeOnly,
    ).toBe(false);
    expect(
      imports.find((i) => i.specifier === './value-aliased-type')?.isTypeOnly,
    ).toBe(false);
    expect(
      imports.find((i) => i.specifier === './real-inline-type')?.isTypeOnly,
    ).toBe(true);

    const specs = extractModuleSpecifiers(tokens);
    expect(specs).toContain('../secret.ts');
    expect(specs).toContain('node:fs/promises');
    expect(specs).toContain('@scope/reexported-pkg');
    expect(specs).not.toContain('<tpl>');
    expect(specs).not.toContain('./not-dynamic');

    const analyzed = analyzeSourceFile(dummyPkg, 'packages/s1/src/imp.ts', src);
    expect(analyzed.internalTypeImports).toEqual(['./real-inline-type']);
    expect(analyzed.builtins).toContain('node:fs/promises');
    expect(analyzed.externalDeps).toContain('@scope/reexported-pkg');
    expect(analyzed.symbols.some((s) => s.name === 'loadLazy')).toBe(true);
  });

  test('[R1-2] Hashbang 跳过、interface extends 泛型对象不截断、无分号类字段调用不吞掉方法', () => {
    const cliBin = `#!/usr/bin/env node
export function boot(arg: string): string {
  return arg.trim()
}
`;
    const binTokens = tokenizeSource(cliBin);
    expect(binTokens[0]?.value).toBe('export');
    expect(
      analyzeSourceFile(dummyPkg, 'packages/s1/bin/a.mjs', cliBin).sloc,
    ).toBe(3);

    const tsSrc = `
export interface TreeCfg extends Base<{ nested: number }> {
  child?: TreeCfg
  extra: Record<string, unknown>
}
export class Worker {
  private items = createItems(10)
  run(x: number): number {
    const base = x + this.items.length
    return base * 2
  }
}
`;
    const res = analyzeSourceFile(dummyPkg, 'packages/s1/src/cls.ts', tsSrc);
    const cfg = res.symbols.find((s) => s.name === 'TreeCfg');
    expect(cfg?.rustReadiness.hazards).toContain('recursive-self-ref');
    expect(cfg?.rustReadiness.hazards).toContain('unbounded-record');
    expect(res.symbols.some((s) => s.name === 'Worker.run')).toBe(true);
    expect(res.symbols.some((s) => s.name === 'Worker.createItems')).toBe(
      false,
    );
  });

  test('[R1-3] detectSideEffects 消除注释/子串误报; Rust 评估消除 Proxy 字符串、无分号 type 箭头与 obj.prop 误报', () => {
    const cleanSrc = `
// HOME directory prefetch and respawn note (no real I/O)
export type Handler = (x: number) => void
export function prefetchRespawn(key: string): string {
  const mode = 'Proxy'
  const label = key === 'HOME' ? mode : 'Direct'
  let total = 0
  total += label.length
  return \`\${label}:\${total}\`
}
export function mutatePropOnly(obj: { total: number }): number {
  let total = 0
  const bump = () => {
    obj.total += 1
  }
  bump()
  return total
}
`;
    const cleanRes = analyzeSourceFile(
      dummyPkg,
      'packages/s1/src/clean.ts',
      cleanSrc,
    );
    expect(cleanRes.sideEffects).toEqual(['pure']);
    expect(cleanRes.rustReadiness.hazards).not.toContain('meta-programming');
    expect(cleanRes.rustReadiness.hazards).not.toContain('mut-closure-capture');

    const unionAnySrc = `
export function parseLoose(v: string | any, m: Map<string, any>): number {
  let acc = 10
  const shrink = () => {
    acc /= 2
  }
  shrink()
  return acc + m.size + String(v).length
}
`;
    const unionRes = analyzeSourceFile(
      dummyPkg,
      'packages/s1/src/loose.ts',
      unionAnySrc,
    );
    const fn = unionRes.symbols.find((s) => s.name === 'parseLoose')!;
    expect(fn.rustReadiness.hazards).toContain('any-type');
    expect(fn.rustReadiness.hazards).toContain('mut-closure-capture');
  });
});

describe('Slice 2 拓扑发现、路径安全围栏与本质预审加固回归测试', () => {
  test('[R2-1] workspaces 对象/嵌套通配/显式路径/排除规则生效; 公开共享库不导致多 CLI 域名坍塌; domain-terms 泛化路径与去泛词', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'multi-layout',
        private: true,
        workspaces: {
          packages: [
            'apps/*',
            'libs/nested/*',
            'tools/extra-cli',
            '!apps/ignored-cli',
          ],
        },
      },
      'apps/alpha-cli/package.json': {
        name: '@demo/alpha-cli',
        bin: { alpha: 'bin/a.mjs' },
        dependencies: { '@demo/pub-shared': '1.0.0' },
      },
      'apps/beta-cli/package.json': {
        name: '@demo/beta-cli',
        bin: { beta: 'bin/b.mjs' },
        dependencies: { '@demo/pub-shared': '1.0.0' },
      },
      'apps/ignored-cli/package.json': {
        name: '@demo/ignored-cli',
        bin: { ign: 'bin/i.mjs' },
      },
      'libs/nested/pub-shared/package.json': {
        name: '@demo/pub-shared',
        version: '1.0.0',
      },
      'tools/extra-cli/package.json': {
        name: '@demo/extra-cli',
        bin: { extra: 'bin/e.mjs' },
      },
      'apps/core-cli/package.json': {
        name: '@demo/core-cli',
        bin: { core: 'bin/c.mjs' },
      },
    });

    const graph = buildWorkspaceGraph(repo);
    const names = graph.packages.map((p) => p.name);
    expect(names).toContain('@demo/alpha-cli');
    expect(names).toContain('@demo/beta-cli');
    expect(names).toContain('@demo/pub-shared');
    expect(names).toContain('@demo/extra-cli');
    expect(names).not.toContain('@demo/ignored-cli');

    const alpha = graph.packages.find((p) => p.name === '@demo/alpha-cli')!;
    const beta = graph.packages.find((p) => p.name === '@demo/beta-cli')!;
    const pubShared = graph.packages.find(
      (p) => p.name === '@demo/pub-shared',
    )!;
    expect(alpha.domainId).not.toBe(beta.domainId);
    expect(pubShared.layer).toBe('shared-lib');
    expect(graph.layerDomainCounts.cli).toBe(4);

    const terms = deriveDomainLeakTerms(graph);
    expect(terms).toContain('alpha');
    expect(terms).toContain('extra');
    expect(terms.some((t) => t.includes('/'))).toBe(false);
    expect(terms).not.toContain('core');

    // 3 字母短产品名 (如 fan) 必须纳入防泄漏词表, 通用 3 字母容器词 (api / kit) 保持豁免
    const shortRepo = makeSandboxRepo({
      'package.json': {
        name: 'short-stem',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/fan-cli/package.json': {
        name: '@demo/fan-cli',
        bin: { fan: 'bin/fan.mjs' },
      },
      'packages/api-cli/package.json': {
        name: '@demo/api-cli',
        bin: { api: 'bin/api.mjs' },
      },
      'packages/kit/package.json': { name: '@demo/kit' },
    });
    const shortTerms = deriveDomainLeakTerms(buildWorkspaceGraph(shortRepo));
    expect(shortTerms).toContain('fan');
    expect(shortTerms).not.toContain('api');
    expect(shortTerms).not.toContain('kit');
  });

  test('[R2-2] assertInsideRepo 拦截仓外软链与盘符路径; walkFilesUnder 跳过悬空软链; 相对解析兼容目录尾斜杠与 tsx/jsx', () => {
    const outside = makeSandboxRepo({ 'secret.txt': 'do-not-touch' });
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'path-guard',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/a/package.json': { name: '@demo/a' },
      'packages/a/src/index.ts': 'export const a = 1;\n',
    });

    const escapeLink = join(repo, 'packages/escape');
    symlinkSync(
      outside,
      escapeLink,
      process.platform === 'win32' ? 'junction' : 'dir',
    );
    expect(() =>
      assertInsideRepo(repo, 'packages/escape/secret.txt', '--file'),
    ).toThrow(/越界/);
    expect(() =>
      assertInsideRepo(repo, 'C:\\Windows\\System32\\cmd.exe', '--file'),
    ).toThrow(/越界/);

    if (process.platform !== 'win32') {
      const brokenLink = join(repo, 'packages/a/src/broken.ts');
      symlinkSync(join(repo, 'packages/a/src/does-not-exist.ts'), brokenLink);
      expect(walkPackageSourceFiles(repo, 'packages/a')).toEqual([
        'packages/a/src/index.ts',
      ]);
    }

    const files = new Set([
      'packages/a/src/sub/index.ts',
      'packages/a/src/view.tsx',
      'packages/a/src/panel/index.tsx',
    ]);
    expect(
      resolveRelativeModuleTarget('packages/a/src/sub/use.ts', './', files),
    ).toBe('packages/a/src/sub/index.ts');
    expect(
      resolveRelativeModuleTarget('packages/a/src/app.ts', './view.jsx', files),
    ).toBe('packages/a/src/view.tsx');
    expect(
      resolveRelativeModuleTarget('packages/a/src/app.ts', './panel', files),
    ).toBe('packages/a/src/panel/index.tsx');
  });

  test('[R2-3] essence-gate 拦截重名既有包、未知内部依赖、缩写垃圾桶符号与去重消费方; public-lib 模拟校验运行期私库依赖', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'gate-harden',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/a-cli/package.json': {
        name: '@demo/a-cli',
        bin: { a: 'bin/a.mjs' },
      },
      'packages/b-cli/package.json': {
        name: '@demo/b-cli',
        bin: { b: 'bin/b.mjs' },
      },
      'packages/priv-core/package.json': {
        name: '@demo/priv-core',
        private: true,
        clisRole: 'shared-lib',
      },
    });
    const graph = buildWorkspaceGraph(repo);

    const dupName = evaluateEssenceProposal(graph, {
      packageName: '@demo/priv-core',
      description: 'Deterministic terminal width calculator primitive',
      consumers: ['@demo/a-cli', '@demo/a-cli', '@demo/b-cli'],
      exportedSymbols: ['ANSIHelper'],
      internalDeps: ['@demo/nonexistent-dep'],
    });
    expect(dupName.passed).toBe(false);
    expect(dupName.metrics.distinctConsumers).toBe(2);
    expect(dupName.violations.some((v) => v.includes('已存在'))).toBe(true);
    expect(dupName.violations.some((v) => v.includes('未知内部依赖'))).toBe(
      true,
    );
    expect(dupName.violations.some((v) => v.includes('ANSIHelper'))).toBe(true);

    const pubOnPriv = simulateNewLibraryExtraction(
      graph,
      '@demo/new-pub',
      'public-lib',
      ['@demo/a-cli', '@demo/b-cli'],
      ['@demo/priv-core'],
    );
    expect(pubOnPriv.some((v) => v.includes('运行期依赖仓内私有库'))).toBe(
      true,
    );
  });
});

describe('Pass 2 · Slice 1 模板插值深度与闭包捕获精准度回归测试', () => {
  const dummyPkg: WorkspacePackageNode = {
    name: '@rb/r7',
    dir: 'packages/r7',
    language: 'ts-bun',
    kind: 'cli',
    layer: 'cli',
    domainId: 'domain:packages/r7',
    isPrivate: true,
    hasBin: true,
    internalDeps: [],
    externalDeps: [],
  };

  test('[R7-1/R7-2] 模板插值 ${ 不截断表达式箭头/对象类型/let 声明; semi:false 表达式箭头后同行外赋值不误报; 嵌套函数含对象参数/返回类型正确检出捕获', () => {
    const tplArrow = [
      'export const formatTag = (a: string, b: number) =>',
      '  `${a.trim().toLowerCase()}-` +',
      '  `${b + 1}-${a.length}`',
      'export type RouteSpec = {',
      '  url: `https://${string}/${string}`;',
      '  extra: Record<string, unknown>;',
      '}',
      'export function withTplLet(name: string): number {',
      '  let label = `hi ${name}`, acc = 0;',
      '  [1, 2].forEach(() => { acc += 1; });',
      '  return label.length + acc;',
      '}',
    ].join('\n');
    const r1 = analyzeSourceFile(dummyPkg, 'packages/r7/src/tpl.ts', tplArrow);
    const fnTag = r1.symbols.find((s) => s.name === 'formatTag')!;
    expect(fnTag.endLine).toBe(3);
    const routeType = r1.symbols.find((s) => s.name === 'RouteSpec')!;
    expect(routeType.rustReadiness.hazards).toContain('unbounded-record');
    const tplLet = r1.symbols.find((s) => s.name === 'withTplLet')!;
    expect(tplLet.rustReadiness.hazards).toContain('mut-closure-capture');

    const noSemiPure = [
      'export function runPure(): number {',
      '  let acc = 0',
      '  const noop = (n: number) => n + 1',
      '  acc += noop(1)',
      '  return acc',
      '}',
      'export function readProp(cfg: { Proxy: boolean }): boolean {',
      '  return cfg.Proxy',
      '}',
    ].join('\n');
    const r2 = analyzeSourceFile(dummyPkg, 'packages/r7/src/p.ts', noSemiPure);
    const pureFn = r2.symbols.find((s) => s.name === 'runPure')!;
    expect(pureFn.rustReadiness.hazards).not.toContain('mut-closure-capture');
    const propFn = r2.symbols.find((s) => s.name === 'readProp')!;
    expect(propFn.rustReadiness.hazards).not.toContain('meta-programming');

    const nestedObjRet = [
      'export function outer(): number {',
      '  let x = 0;',
      '  function inner(opts = { step: 1 }): { a: number } {',
      '    x += opts.step;',
      '    return { a: x };',
      '  }',
      '  return inner().a;',
      '}',
    ].join('\n');
    const r3 = analyzeSourceFile(
      dummyPkg,
      'packages/r7/src/n.ts',
      nestedObjRet,
    );
    const outerFn = r3.symbols.find((s) => s.name === 'outer')!;
    expect(outerFn.rustReadiness.hazards).toContain('mut-closure-capture');
  });
});
