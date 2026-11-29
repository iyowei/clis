import { describe, expect, test } from 'bun:test';

import { extractImports, extractModuleSpecifiers } from './import-parser.ts';
import { tokenizeSource } from './lexer.ts';
import { analyzeSourceFile } from './tokenizer.ts';
import type { WorkspacePackageNode } from './types.ts';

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
