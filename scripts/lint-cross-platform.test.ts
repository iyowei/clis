import { describe, expect, test } from 'bun:test';

import {
  scanRepoCrossPlatformIssues,
  scanSourceForCrossPlatformIssues,
} from './lint-cross-platform.ts';

describe('lint-cross-platform 跨平台 CI 红线静态闸门', () => {
  test('拦截 Windows cmd.exe/ComSpec 传 ["/c", ...] 未启用 windowsVerbatimArguments, 放行安全写法与普通路径数组', () => {
    const bad = [
      "const shellBin = isWin ? (process.env.ComSpec ?? 'cmd.exe') : '/bin/sh';",
      "const shellArgs = isWin ? ['/c', cmdText] : ['-c', cmdText];",
      'spawnSync(shellBin, shellArgs, { timeout: 30_000, stdio: ["ignore", "pipe", "pipe"] });',
    ].join('\n');
    const badFindings = scanSourceForCrossPlatformIssues('scripts/bad.ts', bad);
    expect(badFindings.map((f) => f.rule)).toContain('win32-cmd-verbatim');
    expect(badFindings.map((f) => f.rule)).toContain('env-empty-fallback');

    const safe = [
      "const comspec = env.ComSpec?.trim() || env.COMSPEC?.trim() || 'cmd.exe';",
      'spawnSync(comspec, ["/d", "/s", "/c", `"${cmdText}"`], {',
      '  timeout: 30_000,',
      '  windowsVerbatimArguments: true,',
      '  stdio: ["ignore", "pipe", "pipe"],',
      '});',
    ].join('\n');
    expect(scanSourceForCrossPlatformIssues('scripts/safe.ts', safe)).toEqual(
      [],
    );

    const pathList = "const chunks = [['/a', '/b'], ['/c']];\n";
    expect(
      scanSourceForCrossPlatformIssues('scripts/paths.test.ts', pathList),
    ).toEqual([]);
  });

  test('拦截空串短路回退、对运行期家目录调 posix 路径函数、及子进程测试漏设 USERPROFILE', () => {
    const envBad =
      'const home = process.env.HOME ?? process.env.USERPROFILE;\n';
    expect(
      scanSourceForCrossPlatformIssues('src/a.ts', envBad).map((f) => f.rule),
    ).toEqual(['env-empty-fallback']);

    const posixBad = 'const base = posix.basename(homedir());\n';
    expect(
      scanSourceForCrossPlatformIssues('src/b.ts', posixBad).map((f) => f.rule),
    ).toEqual(['posix-on-runtime-home']);

    const testMissingUserProfile = [
      "import { spawnSync } from 'node:child_process';",
      'spawnSync("bun", ["-v"], {',
      '  env: {',
      '    ...process.env,',
      '    HOME: tmpHome,',
      '  },',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/c.test.ts',
        testMissingUserProfile,
      ).map((f) => f.rule),
    ).toEqual(['isolated-home-win32']);

    const testComplete = [
      "import { spawnSync } from 'node:child_process';",
      'spawnSync("bun", ["-v"], {',
      '  env: {',
      '    ...process.env,',
      '    HOME: tmpHome,',
      '    USERPROFILE: tmpHome,',
      '  },',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/c.test.ts', testComplete),
    ).toEqual([]);
  });

  test('拦截裸 spawn npm/make、测试 python -c 动态大脚本、以及平台解耦语境漏传 windows 的 fileURLToPath', () => {
    const bareNpm = 'spawnSync("npm", ["pack"], { encoding: "utf8" });\n';
    expect(
      scanSourceForCrossPlatformIssues('scripts/pack.ts', bareNpm).map(
        (f) => f.rule,
      ),
    ).toEqual(['win32-bare-cmd-shim']);

    const bareMake = 'spawnSync("make", ["-n", "all"], { timeout: 20_000 });\n';
    expect(
      scanSourceForCrossPlatformIssues('src/m.test.ts', bareMake).map(
        (f) => f.rule,
      ),
    ).toEqual(['darwin-usr-bin-make']);

    const bigPython =
      'spawnSync("python3", ["-c", harnessScript], { timeout: 20_000 });\n';
    expect(
      scanSourceForCrossPlatformIssues('src/p.test.ts', bigPython).map(
        (f) => f.rule,
      ),
    ).toEqual(['python-inline-arg']);

    const tinyPythonProbe =
      'spawnSync(TEST_PYTHON3, ["-c", "import sys; print(1)"], { timeout: 20_000 });\n';
    expect(
      scanSourceForCrossPlatformIssues('src/p.test.ts', tinyPythonProbe),
    ).toEqual([]);

    const badFileUrl = [
      'function resolveEntry(url: string, platform: NodeJS.Platform) {',
      '  const isWin = platform === "win32";',
      '  return fileURLToPath(url);',
      '}',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/entry.ts', badFileUrl).map(
        (f) => f.rule,
      ),
    ).toEqual(['win32-fileurltopath-host']);

    const goodFileUrl = [
      'function resolveEntry(url: string, platform: NodeJS.Platform) {',
      '  const isWin = platform === "win32";',
      '  return fileURLToPath(url, { windows: isWin });',
      '}',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/entry.ts', goodFileUrl),
    ).toEqual([]);
  });

  test('拦截 PTY 驱动 init 向导未通过 PATH 隔离宿主外部探测命令', () => {
    const badPtyInit = [
      "import { spawn } from 'node:child_process';",
      "const ok = spawnSync('script', ['-q', '/dev/null', 'true']).status === 0;",
      'function runPtyInit(execPath: string, home: string) {',
      '  return spawn("sh", ["-c", "cat | script -q /dev/null"], {',
      '    env: { ...process.env, HOME: home, USERPROFILE: home },',
      '  });',
      '}',
      "runPtyInit(process.execPath, ['init'], [], tmpHome);",
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/init.test.ts', badPtyInit).map(
        (f) => f.rule,
      ),
    ).toEqual(['pty-wizard-unisolated-probe']);

    const safePtyInit = [
      "import { spawn } from 'node:child_process';",
      "const ok = spawnSync('script', ['-q', '/dev/null', 'true']).status === 0;",
      'const env: Record<string, string> = { HOME: tmpHome, USERPROFILE: tmpHome };',
      'env.PATH = `${binDir}:${process.env.PATH ?? ""}`;',
      "runPtyInit(process.execPath, ['init'], [], env);",
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/init.test.ts', safePtyInit),
    ).toEqual([]);
  });
});

describe('lint-cross-platform 跨平台测试超时闸门与全仓基线', () => {
  test('拦截扩展超时或重夹具测试文件中未显式设超时的 I/O 生命周期钩子', () => {
    const badHooks = [
      "import { afterAll, afterEach, test } from 'bun:test';",
      'afterEach(async () => { await cleanup(); });',
      'afterAll(() =>',
      '  rmSync(root, {',
      '    recursive: true,',
      '    force: true,',
      '  }),',
      ');',
      "test('deep tree', async () => {}, 20_000);",
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/robustness.test.ts', badHooks).map(
        (f) => [f.rule, f.line],
      ),
    ).toEqual([
      ['test-hook-timeout', 2],
      ['test-hook-timeout', 3],
    ]);

    const shortHook = [
      'afterEach(() => rmSync(root, { recursive: true, force: true }), 5_000);',
      "test('slow', async () => {}, 20_000);",
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/slow.test.ts', shortHook).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-hook-timeout']);

    const safeHooks = [
      'const TIMEOUT_MS = 30_000;',
      'afterEach(cleanup, 20_000);',
      'afterAll(() => rmSync(root, RM_OPTS), TIMEOUT_MS);',
      'afterAll(() => { mock.stop(); });',
      "test('deep tree', async () => {}, 20_000);",
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/safe.test.ts', safeHooks),
    ).toEqual([]);
  });

  test('拦截测试与测试夹具中低于 10_000ms 的 spawnSync/execFileSync 子进程超时', () => {
    const shortProbe =
      'spawnSync(TEST_PYTHON3, ["-c", "import sys; print(1)"], { timeout: 5_000 });\n';
    expect(
      scanSourceForCrossPlatformIssues('src/ipc.fixtures.ts', shortProbe).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-subprocess-timeout']);

    const shortTest = [
      'spawnSync("/usr/bin/python3", ["-c", "import ctypes"], {',
      '  stdio: ["ignore", "pipe", "pipe"],',
      '  timeout: 3000,',
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/e2e.test.ts', shortTest).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-subprocess-timeout']);

    const safeAndIgnored = [
      'spawnSync(TEST_PYTHON3, ["-c", "import sys; print(1)"], { timeout: 20_000 });',
      '// xp-lint-ignore: test-subprocess-timeout',
      'spawnSync(TEST_PYTHON3, ["-c", "import time; time.sleep(5)"], { timeout: 200 });',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/safe.test.ts', safeAndIgnored),
    ).toEqual([]);

    const gitRepoNoTimeout = [
      "test('git fixture', async () => {",
      "  const repo = await makeTempRepo('demo-');",
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'scripts/verify-release.test.ts',
        gitRepoNoTimeout,
      ).map((f) => f.rule),
    ).toEqual(['test-subprocess-timeout']);

    const gitRepoSafe = [
      "test('git fixture', async () => {",
      "  const repo = await makeTempRepo('demo-');",
      '}, 30_000);',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'scripts/verify-release.test.ts',
        gitRepoSafe,
      ),
    ).toEqual([]);

    const winTrashLow = [
      "test.skipIf(process.platform !== 'win32')(",
      "  'win real trash',",
      '  async () => {',
      '    await moveToTrash(singleFile);',
      '  },',
      '  30_000,',
      ');',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/trash-platform.test.ts',
        winTrashLow,
      ).map((f) => f.rule),
    ).toEqual(['test-subprocess-timeout']);

    const winTrashSafe = [
      "test.skipIf(process.platform !== 'win32')(",
      "  'win real trash',",
      '  async () => {',
      '    await moveToTrash(singleFile);',
      '  },',
      '  90_000,',
      ');',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/trash-platform.test.ts',
        winTrashSafe,
      ),
    ).toEqual([]);

    const multiSpawnNoTimeout = [
      "test('multi cli calls', () => {",
      "  spawnSync('bun', ['--version']);",
      "  spawnSync('bun', ['--help']);",
      "  spawnSync('bun', ['lang', 'en']);",
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/i18n.test.ts',
        multiSpawnNoTimeout,
      ).map((f) => f.rule),
    ).toEqual(['test-subprocess-timeout']);

    const multiSpawnSafe = [
      "test('multi cli calls', () => {",
      "  spawnSync('bun', ['--version']);",
      "  spawnSync('bun', ['--help']);",
      "  spawnSync('bun', ['lang', 'en']);",
      '}, 30_000);',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/i18n.test.ts', multiSpawnSafe),
    ).toEqual([]);
  });
});

describe('lint-cross-platform 扩展规则与全仓基线', () => {
  test('拦截 macOS BSD script(1) EOF 未剥除 ^D\\b\\b 回显及测试内硬编码正斜杠路径前缀', () => {
    const rawPtyCancel = [
      "const res = await runPty(runner, [], [{ prompt: '[默认: ~]:', input: '\\u0003' }]);",
      'expect(res.output).toMatch(',
      '  /\\[默认: ~\\][^\\r\\n]*\\r?\\n\\s*\\r?\\n  ! 已取消/,',
      ');',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/cli.cancel.e2e.test.ts',
        rawPtyCancel,
      ).map((f) => f.rule),
    ).toEqual(['macos-pty-eof-echo']);

    const strippedPtyCancel = [
      "const res = await runPty(runner, [], [{ prompt: '[默认: ~]:', input: '\\u0003' }]);",
      "const visibleOutput = res.output.replaceAll('^D\\b\\b', '').replaceAll('^C\\b\\b', '');",
      'expect(visibleOutput).toMatch(',
      '  /\\[默认: ~\\][^\\r\\n]*\\r?\\n\\s*\\r?\\n  ! 已取消/,',
      ');',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/cli.cancel.e2e.test.ts',
        strippedPtyCancel,
      ),
    ).toEqual([]);

    const badPrefixTest = [
      'const onDataDisk = s === mountTop || s.',
      'startsWith(`${mountTop',
      '}/`);\n',
    ].join('');
    expect(
      scanSourceForCrossPlatformIssues(
        'src/trash-platform.test.ts',
        badPrefixTest,
      ).map((f) => f.rule),
    ).toEqual(['posix-on-runtime-home']);

    const safePrefixTest =
      'const onDataDisk = s === mountTop || s.startsWith(`${mountTop}${sep}`);\n';
    expect(
      scanSourceForCrossPlatformIssues(
        'src/trash-platform.test.ts',
        safePrefixTest,
      ),
    ).toEqual([]);
  });

  test('拦截对只读句柄 openSync(..., "r") 调用 fsyncSync (Win32 EPERM)', () => {
    const badFsync = [
      "const fd = openSync(tmp, 'r');",
      'try {',
      '  fsyncSync(fd);',
      '} finally {',
      '  closeSync(fd);',
      '}',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/state.ts', badFsync).map(
        (f) => f.rule,
      ),
    ).toEqual(['win32-fsync-readonly-fd']);

    const safeFsync = [
      "const fd = openSync(tmp, 'wx', 0o644);",
      "writeFileSync(fd, data, 'utf8');",
      'fsyncSync(fd);',
      'closeSync(fd);',
    ].join('\n');
    expect(scanSourceForCrossPlatformIssues('src/state.ts', safeFsync)).toEqual(
      [],
    );
  });

  test('拦截 test.if 形态与 e2e.fixtures 的 runCli 多子进程未设扩展超时', () => {
    const badRunCli = [
      "import { runCli } from './cli.e2e.fixtures.ts';",
      'test.if(ok)("multi", () => {',
      "  runCli('bun', ['a']);",
      "  runCli('bun', ['b']);",
      "  runCli('bun', ['c']);",
      '});',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/i18n.test.ts', badRunCli).map(
        (f) => f.rule,
      ),
    ).toEqual(['test-subprocess-timeout']);

    const safeRunCli = [
      "import { runCli } from './cli.e2e.fixtures.ts';",
      'test.if(ok)("multi", () => {',
      "  runCli('bun', ['a']);",
      "  runCli('bun', ['b']);",
      "  runCli('bun', ['c']);",
      '}, 30_000);',
    ].join('\n');
    expect(
      scanSourceForCrossPlatformIssues('src/i18n.test.ts', safeRunCli),
    ).toEqual([]);
  });

  test('拦截生产包源码裸名 spawn、PowerShell -Command $args[0]、.toEndWith、重型编码超时与互引测试', () => {
    const r = (f: string, src: string): string[] =>
      scanSourceForCrossPlatformIssues(f, src).map((x) => x.rule);
    expect(
      r('packages/demo/src/detect.ts', "spawnSync('reg.exe', ['query']);\n"),
    ).toEqual(['win32-bare-exec-cwd']);
    expect(
      r('packages/demo/src/variables.ts', "spawnSync('git', ['config']);\n"),
    ).toEqual(['win32-bare-exec-cwd']);
    expect(
      r(
        'packages/demo/src/detect.ts',
        "spawnSync('/usr/bin/defaults', ['read']);\n",
      ),
    ).toEqual([]);
    expect(
      r(
        'packages/demo/src/variables.test.ts',
        "spawnSync('git', ['status'], { timeout: 20_000 });\n",
      ),
    ).toEqual([]);
    expect(
      r(
        'src/win.test.ts',
        "spawnSync(psBin, ['-NoProfile', '-Command', 'ParseFile($args[0])', psFile], { timeout: 20_000 });\n",
      ),
    ).toEqual(['pwsh-command-args']);
    expect(
      r(
        'src/win.test.ts',
        "spawnSync(psBin, ['-NoProfile', '-Command', 'ParseFile($env:SCRIPT_PATH)'], { env: { ...process.env, SCRIPT_PATH: psFile }, timeout: 20_000 });\n",
      ),
    ).toEqual([]);
    expect(
      r(
        'src/path.test.ts',
        'expect(result.bundleDirs[0]).toEndWith(`/app-${fp}`);\n',
      ),
    ).toEqual(['posix-on-runtime-home']);
    expect(
      r('src/path.test.ts', 'expect(targetUrl).toEndWith("/health");\n'),
    ).toEqual([]);
    expect(
      r(
        'src/c.test.ts',
        "import { f } from './other.test.ts';\ntest('a', async () => { await enc.avif().toBuffer(); });\ntest('b', async () => { await optimizeLosslessPng(buf); });\n",
      ),
    ).toEqual([
      'no-cross-test-import',
      'test-subprocess-timeout',
      'test-subprocess-timeout',
    ]);
    expect(
      r(
        'src/c.test.ts',
        "import { f } from './other-fixtures.ts';\ntest('a', async () => { await enc.avif().toBuffer(); }, 60_000);\ntest('b', async () => { await optimizeLosslessPng(buf); }, 60_000);\n",
      ),
    ).toEqual([]);
  });

  test('全仓扫描零跨平台 CI 红线违规', () => {
    expect(scanRepoCrossPlatformIssues()).toEqual([]);
  });
});
