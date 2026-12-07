/**
 * 跨平台测试超时扫描原语 (`lint-cross-platform-scan.ts` / `lint-cross-platform-hooks.ts`) 专项单测:
 * 覆盖本地辅助函数传递子进程权重、循环内子进程、内外层超时失配、正则字面量括号防护与单行精确列对齐。
 */
import { describe, expect, test } from 'bun:test';

import { scanSourceForCrossPlatformIssues } from '../lint-cross-platform.ts';
import { maskLiteralsKeepCols } from './lint-cross-platform-scan.ts';

describe('lint-cross-platform-scan 传递子进程、循环与词法守卫', () => {
  test('追踪同文件辅助函数的 1~2 跳传递子进程调用, 拦截总计 >= 3 次且缺扩展超时的测试', () => {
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

    const wrappedSafe = wrappedMulti.replace('\n});', '\n}, 60_000);');
    expect(
      scanSourceForCrossPlatformIssues('src/tier.e2e.test.ts', wrappedSafe),
    ).toEqual([]);

    // 带对象字面量返回类型的 function 声明与含函数类型参数的箭头函数均能完整扫描函数体
    const typedHelpers = [
      'function execBox(args: string[]): { status: number | null; out: string } {',
      '  const r = spawnSync("bun", args, { encoding: "utf8" });',
      '  return { status: r.status, out: r.stdout };',
      '}',
      'const withHook = (cb: () => void) => {',
      '  cb();',
      '  return execBox(["--help"]);',
      '};',
      'test("typed helpers", () => {',
      '  execBox(["a"]);',
      '  withHook(() => {});',
      '  withHook(() => {});',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/typed.e2e.test.ts',
        typedHelpers,
      ).map((f) => f.rule),
    ).toEqual(['test-subprocess-timeout']);
  });

  test('test 内部声明的局部辅助函数不重复计数; 放入 for/while 循环 (含循环头对象字面量) 则拦截', () => {
    const singleInner = [
      'test("single inner helper", () => {',
      '  const run = (arg: string) => spawnSync("sh", ["-c", arg]);',
      '  expect(run("echo 1").status).toBe(0);',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/single.test.ts', singleInner),
    ).toEqual([]);

    const loopWithObjHeader = [
      "import { runCli } from './cli.e2e.fixtures.ts';",
      'test("loop over payloads", () => {',
      '  for (const payload of [',
      '    { mode: "a" },',
      '    { mode: "b" },',
      '  ]) {',
      '    runCli("node", [JSON.stringify(payload)]);',
      '  }',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/loop.e2e.test.ts',
        loopWithObjHeader,
      ).map((f) => f.rule),
    ).toEqual(['test-subprocess-timeout']);

    const loopInnerHelper = [
      'test("loop inner helper", () => {',
      '  const envRun = (d: string) => spawnSync("sh", ["-c", d]);',
      '  for (const d of ["a", "b"]) {',
      '    expect(envRun(d).status).toBe(0);',
      '  }',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/loop.test.ts', loopInnerHelper).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-subprocess-timeout']);
    expect(
      scanSourceForCrossPlatformIssues(
        'src/loop.test.ts',
        loopInnerHelper.replace('\n});', '\n}, 30_000);'),
      ),
    ).toEqual([]);
  });

  test('内层子进程设 >= 10_000ms 超时但外层 test() 仍留默认 5s 时拦截; 放行同步设置外层超时与单行写法', () => {
    const mismatch = [
      'test("inner timeout exceeds bun default", () => {',
      '  spawnSync("node", ["-v"], { timeout: 20_000 });',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/smoke.test.ts', mismatch).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-subprocess-timeout']);

    const singleLineSafe =
      'test("long descriptive single-line test name", () => { spawnSync("node", ["-v"], { timeout: 20_000 }); }, 30_000);\n';
    expect(
      scanSourceForCrossPlatformIssues('src/smoke.test.ts', singleLineSafe),
    ).toEqual([]);
  });

  test('正则字面量内的转义右括号不破坏括号配平, 非子进程同名辅助函数零误报', () => {
    const line = 'expect(out).toMatch(/foo\\)\\][^\\r\\n]*/);';
    const masked = maskLiteralsKeepCols(line);
    expect(masked.length).toBe(line.length);
    expect(masked).not.toContain('\\)');

    const regexWithTimeout = [
      "import { spawn } from 'node:child_process';",
      'function runPtyDemo() {',
      '  return spawn("sh", ["-c", "true"]);',
      '}',
      'test("pty cancel with regex paren", async () => {',
      '  const out = String(runPtyDemo());',
      '  runPtyDemo();',
      '  runPtyDemo();',
      '  expect(out).toMatch(/prompt\\)\\][^\\r\\n]*/);',
      '}, 30_000);',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/pty.e2e.test.ts', regexWithTimeout),
    ).toEqual([]);

    const pureInProcessHelper = [
      'function runCli(args: string[]) { return args.length; }',
      'test("in-process runCli", () => {',
      '  runCli(["a"]);',
      '  runCli(["b"]);',
      '  runCli(["c"]);',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/unit.test.ts', pureInProcessHelper),
    ).toEqual([]);
  });
});
