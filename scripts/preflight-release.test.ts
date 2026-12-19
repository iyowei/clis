/**
 * `scripts/preflight-release.ts` 本地发布预检逻辑单测:
 * 参数解析、可发布包筛选与按名筛选、干净树/锁文件短路与逐包 verify:release 结果汇总。
 */
import { describe, expect, test } from 'bun:test';

import type { WorkspacePackage } from './lib/workspace.ts';
import {
  type PreflightArgs,
  type PreflightRuntime,
  collectPublishTargets,
  parsePreflightArgs,
  runPreflight,
  selectTargets,
} from './preflight-release.ts';

const pkg = (
  name: string,
  dir: string,
  manifest: Record<string, unknown>,
): WorkspacePackage => ({ name, dir, manifest });

const SAMPLE: WorkspacePackage[] = [
  pkg('@demo/alpha', 'packages/alpha', {
    scripts: { 'verify:release': 'bun scripts/verify-release.ts' },
  }),
  pkg('@demo/alpha-cli', 'packages/alpha-cli', {
    scripts: { 'verify:release': 'bun scripts/verify-release.ts' },
  }),
  pkg('@demo/draft', 'packages/draft', {
    private: true,
    scripts: { 'verify:release': 'bun scripts/verify-release.ts' },
  }),
  pkg('@demo/no-verify', 'packages/no-verify', {
    scripts: { build: 'bun scripts/build.ts' },
  }),
];

const capture = (): {
  out: string[];
  err: string[];
  io: { out: (line: string) => void; err: (line: string) => void };
} => {
  const out: string[] = [];
  const err: string[] = [];
  return {
    out,
    err,
    io: {
      out: (line) => {
        out.push(line);
      },
      err: (line) => {
        err.push(line);
      },
    },
  };
};

const baseArgs = (patch: Partial<PreflightArgs> = {}): PreflightArgs => ({
  build: false,
  packages: [],
  help: false,
  ...patch,
});

const makeRuntime = (
  patch: Partial<PreflightRuntime> = {},
): PreflightRuntime => ({
  listPackages: () => SAMPLE,
  readGitStatus: () => '',
  lockfileIssues: () => [],
  runBuild: () => ({ status: 0, output: '' }),
  runVerify: () => ({ status: 0, output: '' }),
  ...patch,
});

describe('preflight-release 参数与目标筛选', () => {
  test('解析 --build / --packages (空格与等号) / --help, 拒绝未知参数与缺值', () => {
    expect(parsePreflightArgs([])).toEqual({
      ok: true,
      value: baseArgs(),
    });
    expect(parsePreflightArgs(['--build', '--packages', 'a, b'])).toEqual({
      ok: true,
      value: baseArgs({ build: true, packages: ['a', 'b'] }),
    });
    expect(parsePreflightArgs(['--packages=@demo/a,alpha-cli'])).toEqual({
      ok: true,
      value: baseArgs({ packages: ['@demo/a', 'alpha-cli'] }),
    });
    expect(parsePreflightArgs(['-h'])).toEqual({
      ok: true,
      value: baseArgs({ help: true }),
    });
    expect(parsePreflightArgs(['--packages'])).toEqual({
      ok: false,
      error: '--packages 缺少取值 (逗号分隔的包名或目录)',
    });
    expect(parsePreflightArgs(['--packages', '--build'])).toEqual({
      ok: false,
      error: '--packages 缺少取值 (逗号分隔的包名或目录)',
    });
    expect(parsePreflightArgs(['--packages='])).toEqual({
      ok: false,
      error: '--packages 取值不能为空',
    });
    expect(parsePreflightArgs(['--bogus'])).toEqual({
      ok: false,
      error: '未知参数: --bogus',
    });
  });

  test('仅保留非 private 且声明 verify:release 的包, 支持按包名/目录/目录末段筛选', () => {
    const targets = collectPublishTargets(SAMPLE);
    expect(targets).toEqual([
      { name: '@demo/alpha', dir: 'packages/alpha' },
      { name: '@demo/alpha-cli', dir: 'packages/alpha-cli' },
    ]);
    expect(selectTargets(targets, [])).toEqual(targets);
    expect(selectTargets(targets, ['@demo/alpha'])).toEqual([targets[0]!]);
    expect(selectTargets(targets, ['packages/alpha-cli'])).toEqual([
      targets[1]!,
    ]);
    expect(selectTargets(targets, ['ALPHA-CLI'])).toEqual([targets[1]!]);
    expect(selectTargets(targets, ['draft'])).toEqual([]);
  });
});

describe('runPreflight 行为', () => {
  test('脏工作树与锁文件漂移直接拒绝, 不执行 verify:release', () => {
    let verifyCalls = 0;
    const dirty = capture();
    const dirtyCode = runPreflight(
      baseArgs(),
      '/repo',
      makeRuntime({
        readGitStatus: () => ' M packages/alpha/src/a.ts\n?? scratch.md\n',
        runVerify: () => {
          verifyCalls += 1;
          return { status: 0, output: '' };
        },
      }),
      dirty.io,
    );
    expect(dirtyCode).toBe(1);
    expect(dirty.err.join('\n')).toContain('工作树不干净');
    expect(dirty.err.join('\n')).toContain('packages/alpha/src/a.ts');

    const lockBad = capture();
    const lockCode = runPreflight(
      baseArgs(),
      '/repo',
      makeRuntime({
        lockfileIssues: () => ['[packages/alpha] version — 不一致'],
      }),
      lockBad.io,
    );
    expect(lockCode).toBe(1);
    expect(lockBad.err.join('\n')).toContain(
      '锁文件或发布隔离配置存在 1 项问题',
    );
    expect(verifyCalls).toBe(0);
  });

  test('全部通过时输出全绿摘要, --packages 只跑命中包', () => {
    const calls: string[] = [];
    const { out, err, io } = capture();
    const code = runPreflight(
      baseArgs({ packages: ['alpha-cli'] }),
      '/repo',
      makeRuntime({
        runVerify: (_root, target) => {
          calls.push(target.name);
          return { status: 0, output: '' };
        },
      }),
      io,
    );
    expect(code).toBe(0);
    expect(calls).toEqual(['@demo/alpha-cli']);
    expect(out).toEqual([
      '✓ @demo/alpha-cli (packages/alpha-cli)',
      '发布预检全绿 ✓ (1 个可发布包)',
    ]);
    expect(err).toEqual([]);
  });

  test('单包失败继续检查其余包并汇总退出码 1; 未匹配返回 2', () => {
    const calls: string[] = [];
    const { out, err, io } = capture();
    const code = runPreflight(
      baseArgs(),
      '/repo',
      makeRuntime({
        runVerify: (_root, target) => {
          calls.push(target.name);
          return target.name === '@demo/alpha'
            ? { status: 1, output: '发行面包内多出 README.backup' }
            : { status: 0, output: '' };
        },
      }),
      io,
    );
    expect(code).toBe(1);
    expect(calls).toEqual(['@demo/alpha', '@demo/alpha-cli']);
    expect(out).toContain('✗ @demo/alpha (packages/alpha)');
    expect(out).toContain('✓ @demo/alpha-cli (packages/alpha-cli)');
    expect(err.join('\n')).toContain('1/2 个可发布包未通过 verify:release');
    expect(err.join('\n')).toContain('发行面包内多出 README.backup');

    const none = capture();
    expect(
      runPreflight(
        baseArgs({ packages: ['missing'] }),
        '/repo',
        makeRuntime(),
        none.io,
      ),
    ).toBe(2);
    expect(none.err.join('\n')).toContain('未匹配到任何可发布包');
  });

  test('--build 失败即短路返回 1; 成功后才进入逐包校验', () => {
    const calls: string[] = [];
    const bad = capture();
    const badCode = runPreflight(
      baseArgs({ build: true }),
      '/repo',
      makeRuntime({
        runBuild: () => ({ status: 3, output: 'tsc 报错' }),
        runVerify: (_root, target) => {
          calls.push(target.name);
          return { status: 0, output: '' };
        },
      }),
      bad.io,
    );
    expect(badCode).toBe(1);
    expect(calls).toEqual([]);
    expect(bad.err.join('\n')).toContain('构建失败 (退出码 3)');

    const ok = capture();
    const okCode = runPreflight(
      baseArgs({ build: true, packages: ['@demo/alpha'] }),
      '/repo',
      makeRuntime(),
      ok.io,
    );
    expect(okCode).toBe(0);
    expect(ok.out[0]).toContain('强制顺序重建全部产物');
    expect(ok.out).toContain('发布预检全绿 ✓ (1 个可发布包)');
  });
});
