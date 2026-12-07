/**
 * 跨平台测试超时扫描原语 (`lint-cross-platform-mask.ts` / `lint-cross-platform-scan.ts` / `lint-cross-platform-hooks.ts`) 专项单测:
 * 覆盖同文件辅助函数传递子进程权重、循环传递、内外层超时传递、泛型/类型注解、嵌套修饰符、Bun 选项对象与 UTF-16/模板/注释词法守卫。
 */
import { describe, expect, test } from 'bun:test';

import { scanSourceForCrossPlatformIssues } from '../lint-cross-platform.ts';
import { maskLiteralsKeepCols } from './lint-cross-platform-scan.ts';

describe('lint-cross-platform-scan 传递子进程、循环与词法守卫', () => {
  test('追踪同文件辅助函数 1~2 跳传递子进程 (含泛型、类型注解、长签名与 $ 命名), 放行属性方法与非子进程同名函数', () => {
    const wrappedMulti = [
      "import { spawnSync } from 'node:child_process';",
      'const runTool = (args: string[]) => spawnSync("bun", args, { encoding: "utf8" });',
      'function assertTierA() {',
      '  runTool(["--help"]);',
      '  runTool(["--bad"]);',
      '}',
      'function assertTierB() {',
      '  runTool(["--help"]);',
      '  runTool(["--bad"]);',
      '}',
      'test("two tiers", () => {',
      '  assertTierA();',
      '  assertTierB();',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/tier.e2e.test.ts',
        wrappedMulti,
      ).map((f) => f.rule),
    ).toEqual(['test-subprocess-timeout']);
    expect(
      scanSourceForCrossPlatformIssues(
        'src/tier.e2e.test.ts',
        wrappedMulti.replace('\n});', '\n}, 60_000);'),
      ),
    ).toEqual([]);

    // 泛型函数、带类型标注的 const 箭头、含 Promise<() => { ok: boolean }> 多行返回类型及 $ 命名辅助函数
    const exoticHelpers = [
      'function runTyped<T>(args: string[]): T { return JSON.parse(spawnSync("bun", args).stdout) as T; }',
      'const runArrow: (a: string[]) => Promise<() => {',
      '  ok: boolean;',
      '}> = (args) => {',
      '  Bun.spawnSync(["bun", ...args]);',
      '  return Promise.resolve(() => ({ ok: true }));',
      '};',
      'function $exec(args: string[]) { return spawnSync("bun", args); }',
      'test("exotic x3", () => {',
      '  runTyped<number>(["a"]);',
      '  runArrow(["b"]);',
      '  $exec(["c"]);',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/exotic.test.ts', exoticHelpers).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-subprocess-timeout']);

    // 超过 8 行参数列表的多行箭头函数仍被识别
    const longArrow = [
      'const runLong = (',
      '  a: string, b: string, c: string, d: string,',
      '  e: string, f: string, g: string, h: string,',
      '  i: string, j: string,',
      '): void => {',
      '  spawnSync("bun", [a, b, c, d, e, f, g, h, i, j]);',
      '};',
      'test("long sig", () => {',
      '  runLong("1","2","3","4","5","6","7","8","9","0");',
      '  runLong("1","2","3","4","5","6","7","8","9","0");',
      '  runLong("1","2","3","4","5","6","7","8","9","0");',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/long.test.ts', longArrow).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-subprocess-timeout']);

    // 属性方法 obj.run() 不误计为同文件 run() 辅助函数; 纯进程内 helper 零误报
    const methodAndPure = [
      'function run(args: string[]) { return spawnSync("bun", args); }',
      'function pureCli(args: string[]) { return args.length; }',
      'test("obj method & pure helper", () => {',
      '  obj.run(); obj.run(); obj.run();',
      '  pureCli(["a"]); pureCli(["b"]); pureCli(["c"]);',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/unit.test.ts', methodAndPure),
    ).toEqual([]);
  });

  test('局部括号表达式不吞噬后续子进程; 循环检测覆盖 for/for-await/do-while 与辅助函数内循环且不误伤外层同行 for', () => {
    // 非箭头的括号表达式 const parsed = ( ... ).a 不得误判为 innerHelper 吞掉后续 spawnSync
    const parenExprBeforeArrow = [
      'test("paren expr not helper", () => {',
      '  const parsed = (',
      '    JSON.parse(raw) as { a: number }',
      '  ).a;',
      '  spawnSync("bun", ["-v"]);',
      '  spawnSync("bun", ["-v"]);',
      '  spawnSync("bun", ["-v"]);',
      '  const f = (n: number) => n + 1;',
      '  expect(f(parsed)).toBe(2);',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/paren.test.ts',
        parenExprBeforeArrow,
      ).map((f) => f.rule),
    ).toEqual(['test-subprocess-timeout']);

    // 单次调用内部含循环的辅助函数应被拦截
    const helperLoop = [
      'function runAll(items: string[]) {',
      '  for (const item of items) spawnSync("bun", [item]);',
      '}',
      'test("loop helper", () => {',
      '  runAll(["a", "b", "c"]);',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/hloop.test.ts', helperLoop).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-subprocess-timeout']);

    // for await 与 do ... while 循环拦截
    const forAwait = [
      'test("for await", async () => {',
      '  for await (const item of items) spawnSync("bun", [item]);',
      '});',
    ].join('\n');
    const doWhile = [
      'test("do while", () => {',
      '  let n = 0;',
      '  do { spawnSync("bun", ["-v"]); n += 1; } while (n < 3);',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/fa.test.ts', forAwait).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-subprocess-timeout']);
    expect(
      scanSourceForCrossPlatformIssues('src/dw.test.ts', doWhile).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-subprocess-timeout']);

    // test 内局部 helper 单次调用放行, 同行外层 for 驱动单次测试不误判
    const singleInnerAndOuterFor = [
      'test("single inner helper", () => {',
      '  const run = (arg: string) => spawnSync("sh", ["-c", arg]);',
      '  expect(run("echo 1").status).toBe(0);',
      '});',
      'for (const rt of ["bun", "node"]) test(rt, () => { spawnSync(rt, ["-v"]); });',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/single.test.ts',
        singleInnerAndOuterFor,
      ),
    ).toEqual([]);
  });
});

describe('lint-cross-platform-scan 内外超时传递与词法屏蔽边界', () => {
  test('内外层超时失配传递辅助函数与顶层常量, 支持嵌套 test.skipIf(fn()) 与 Bun 选项对象超时', () => {
    const helperTimeout = [
      'const TIMEOUT_MS = 20_000;',
      'const runTool = (args: string[]) => spawnSync("bun", args, { timeout: TIMEOUT_MS });',
      'test.skipIf(isUnsupported())("calls helper with 20s timeout", () => {',
      '  runTool(["--help"]);',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/helper-to.test.ts',
        helperTimeout,
      ).map((f) => f.rule),
    ).toEqual(['test-subprocess-timeout']);

    // 支持第 3 参或第 2 参 Bun options 对象 { timeout: 30_000 }
    const optsThird = [
      'test("opts 3rd", () => {',
      '  spawnSync("bun", ["a"]); spawnSync("bun", ["b"]); spawnSync("bun", ["c"]);',
      '}, { timeout: 30_000 });',
    ].join('\n');
    const optsSecond = [
      'test("opts 2nd", { timeout: 30_000 }, () => {',
      '  spawnSync("bun", ["a"]); spawnSync("bun", ["b"]); spawnSync("bun", ["c"]);',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/opts3.test.ts', optsThird),
    ).toEqual([]);
    expect(
      scanSourceForCrossPlatformIssues('src/opts2.test.ts', optsSecond),
    ).toEqual([]);
  });

  test('UTF-16 代理对 emoji、多行/嵌套模板插值、正则内引号/转义括号与行内块注释均保持精确列对齐与配平', () => {
    const emojiLine =
      'test("🚀 launch", () => { spawnSync("bun", ["-v"], { timeout: 20_000 }); }, 30_000);';
    expect(maskLiteralsKeepCols(emojiLine).length).toBe(emojiLine.length);
    expect(
      scanSourceForCrossPlatformIssues('src/emoji.test.ts', `${emojiLine}\n`),
    ).toEqual([]);

    // 模板插值内的子进程调用不得被屏蔽吞掉
    const spawnInTpl = [
      'test("spawn in template", () => {',
      '  const s = `${spawnSync("bun", ["a"]).stdout}-${spawnSync("bun", ["b"]).stdout}-${spawnSync("bun", ["c"]).stdout}`;',
      '  expect(s).toBeTruthy();',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/tpl-sub.test.ts', spawnInTpl).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-subprocess-timeout']);

    // 多行模板含未闭合 `(`、嵌套模板 + `${/a\)/.test(...)}`、正则含单引号后接 `// )` 与行内块注释 `/* ) */`
    const complexLex = [
      'test("complex lexical", () => {',
      '  const ml = `line1 (',
      '  line2`;',
      '  const nested = `prefix ${/a\\)/.test(foo(1, `inner`))} suffix`;',
      '  expect(ml + nested).toMatch(/[\'"]/); // )',
      '  /* ) */',
      '  spawnSync("bun", ["a"]);',
      '  spawnSync("bun", ["b"]);',
      '  spawnSync("bun", ["c"]);',
      '}, 30_000);',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/lex.test.ts', complexLex),
    ).toEqual([]);
  });
});
