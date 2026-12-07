/**
 * generate.ts 收尾 hooks 与二道自检边界单测 (CREATE-P0-4 / CREATE-P0-6)。
 * 独立分文件以守 max-lines 门禁并精准注入子进程 spawner, 不依赖宿主是否安装 git / bun。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { makeTmpRoot } from '../../../scripts/lib/tmp-root.ts';
import {
  type HookSpawnResult,
  type HookSpawner,
  TargetRejectedError,
  assertTargetAvailable,
  buildBatchInvocation,
  cleanInstallEnv,
  createGitInitHook,
  createInstallHook,
  generateProject,
  resolveHookCommand,
  stripTrailingSepPreservingRoot,
} from './generate.ts';
import { ORIGINAL } from './template-snapshot.ts';
import { parseFlags, validateRepoUrl } from './variables.ts';

const createdRoots: string[] = [];
afterEach(() => {
  for (const root of createdRoots.splice(0)) {
    rmSync(root, { recursive: true, force: true });
  }
}, 30_000);

function fakeResult(patch: Partial<HookSpawnResult>): HookSpawnResult {
  return {
    stderr: '',
    status: 0,
    signal: null,
    ...patch,
  };
}

describe('cleanInstallEnv 与 resolveHookCommand (CREATE-P0-4)', () => {
  test('cleanInstallEnv 剥离 npm_execpath 与 npm_lifecycle_* (大小写不敏感), 保留其余变量', () => {
    const cleaned = cleanInstallEnv({
      PATH: '/usr/bin',
      HOME: '/tmp/home',
      npm_execpath: '/usr/lib/npm-cli.js',
      NPM_EXECPATH: '/dup',
      npm_lifecycle_event: 'create',
      npm_lifecycle_script: 'create-clis',
      KEEP_ME: 'yes',
    });

    expect(cleaned.PATH).toBe('/usr/bin');
    expect(cleaned.KEEP_ME).toBe('yes');
    expect(cleaned.npm_execpath).toBeUndefined();
    expect(cleaned.NPM_EXECPATH).toBeUndefined();
    expect(cleaned.npm_lifecycle_event).toBeUndefined();
    expect(cleaned.npm_lifecycle_script).toBeUndefined();
  });

  test('resolveHookCommand 在 win32 按绝对 PATH 解析 .exe / .com / .cmd 且拦截相对/盘根路径', () => {
    expect(resolveHookCommand('bun', { platform: 'darwin' })).toEqual({
      command: 'bun',
      isBatch: false,
    });

    expect(
      resolveHookCommand('bun', {
        platform: 'win32',
        pathEnv: '.;/usr/bin;C:\\tools',
        fileProbe: (candidate) => candidate === 'C:\\tools\\bun.exe',
      }),
    ).toEqual({ command: 'C:\\tools\\bun.exe', isBatch: false });

    expect(
      resolveHookCommand('bun', {
        platform: 'win32',
        pathEnv: '"C:\\Program Files\\bun"',
        fileProbe: (candidate) =>
          candidate === 'C:\\Program Files\\bun\\bun.cmd',
      }),
    ).toEqual({ command: 'C:\\Program Files\\bun\\bun.cmd', isBatch: true });

    expect(
      resolveHookCommand('bun', {
        platform: 'win32',
        pathEnv: ';/usr/bin;relative',
        fileProbe: () => true,
      }),
    ).toEqual({ command: 'bun', isBatch: false });
  });
});

describe('buildBatchInvocation Windows .cmd 安全转义', () => {
  test('含括号与空格的标准安装路径双引号包裹且绝不在引号内插入 ^', () => {
    const inv = buildBatchInvocation(
      'C:\\Program Files (x86)\\Git\\cmd\\git.cmd',
      ['init', '--quiet'],
      { ComSpec: 'C:\\Windows\\System32\\cmd.exe' },
    );
    expect(inv).toEqual({
      command: 'C:\\Windows\\System32\\cmd.exe',
      args: [
        '/d',
        '/s',
        '/c',
        '""C:\\Program Files (x86)\\Git\\cmd\\git.cmd" init --quiet"',
      ],
      windowsVerbatimArguments: true,
    });
  });

  test('含 & 元字符路径由双引号保护, 不插入 ^ 破坏字面路径', () => {
    const inv = buildBatchInvocation('C:\\Tools & Utils\\bun.cmd', ['install']);
    expect(inv).toEqual({
      command: 'C:\\Windows\\System32\\cmd.exe',
      args: ['/d', '/s', '/c', '""C:\\Tools & Utils\\bun.cmd" install"'],
      windowsVerbatimArguments: true,
    });
  });

  test('含 %VAR% / !VAR! 时拆分引号: 路径用 ^ 转义, 参数用 ^^^ 转义防双层展开', () => {
    const inv = buildBatchInvocation(
      'C:\\dir\\%VAR%\\!BANG!\\git.cmd',
      ['commit', '-m', 'a%VAR%!BANG!'],
      {},
    );
    expect(inv.args[3]).toBe(
      '""C:\\dir\\\\"^%"VAR"^%"\\\\"^!"BANG"^!"\\git.cmd" commit -m "a"^^^%"VAR"^^^%^^^!"BANG"^^^!"',
    );
  });

  test('常规段末尾反斜杠倍增防闭合引号被吞', () => {
    const inv = buildBatchInvocation('C:\\tools\\git.cmd', [
      'C:\\dir with space\\',
      'C:\\two slashes\\\\',
      '',
    ]);
    expect(inv.args[3]).toBe(
      '""C:\\tools\\git.cmd" "C:\\dir with space\\\\" "C:\\two slashes\\\\\\\\" """',
    );
  });

  test('空、空白或相对 ComSpec / COMSPEC 回退到绝对 SystemRoot\\System32\\cmd.exe (绝不裸调 cmd.exe)', () => {
    expect(
      buildBatchInvocation('C:\\tools\\bun.cmd', ['install'], {
        ComSpec: '',
        COMSPEC: '   ',
      }).command,
    ).toBe('C:\\Windows\\System32\\cmd.exe');

    expect(
      buildBatchInvocation('C:\\tools\\bun.cmd', ['install'], {
        ComSpec: 'cmd.exe',
        SystemRoot: 'D:\\Win',
      }).command,
    ).toBe('D:\\Win\\System32\\cmd.exe');

    expect(
      buildBatchInvocation('C:\\tools\\bun.cmd', ['install'], {
        ComSpec: '  ',
        COMSPEC: '  C:\\Windows\\System32\\cmd.exe  ',
      }).command,
    ).toBe('C:\\Windows\\System32\\cmd.exe');
  });

  test('路径或参数含双引号、换行、回车、空字节或空路径时直接拒收抛错', () => {
    for (const badPath of [
      '',
      'C:\\a"b\\git.cmd',
      'C:\\a\nb\\git.cmd',
      'C:\\a\rb\\git.cmd',
      'C:\\a\0b\\git.cmd',
    ]) {
      expect(() => buildBatchInvocation(badPath, ['init'])).toThrow();
    }
    for (const badArg of [
      'hello"world',
      'line1\nline2',
      'line1\rline2',
      'null\0byte',
    ]) {
      expect(() => buildBatchInvocation('C:\\git.cmd', [badArg])).toThrow();
    }
  });
});

describe('createGitInitHook 加固 (CREATE-P0-4)', () => {
  test('清洗 GIT_* 环境变量, 防止宿主 git hook 污染目标目录', () => {
    const prevGitDir = process.env.GIT_DIR;
    const prevWorkTree = process.env.GIT_WORK_TREE;
    process.env.GIT_DIR = '/host/.git';
    process.env.GIT_WORK_TREE = '/host';
    try {
      let seenEnv: Record<string, string> = {};
      const spawner: HookSpawner = (_cmd, _args, opts) => {
        seenEnv = opts.env;
        return fakeResult({ status: 0 });
      };
      createGitInitHook(spawner)('/tmp/new-proj');
      expect(seenEnv.GIT_DIR).toBeUndefined();
      expect(seenEnv.GIT_WORK_TREE).toBeUndefined();
    } finally {
      if (prevGitDir === undefined) delete process.env.GIT_DIR;
      else process.env.GIT_DIR = prevGitDir;
      if (prevWorkTree === undefined) delete process.env.GIT_WORK_TREE;
      else process.env.GIT_WORK_TREE = prevWorkTree;
    }
  });

  test('未装 git (ENOENT) 或 stderr 为 null 时不空指针崩溃并给出清晰指引', () => {
    const enoent = Object.assign(new Error('spawn git ENOENT'), {
      code: 'ENOENT',
    });
    const missingGit: HookSpawner = () =>
      fakeResult({
        status: null,
        stderr: null as unknown as string,
        error: enoent,
      });
    expect(() => createGitInitHook(missingGit)('/tmp/new-proj')).toThrow(
      /--no-git/,
    );

    const nullStderrFail: HookSpawner = () =>
      fakeResult({
        status: 128,
        stderr: null as unknown as string,
      });
    expect(() => createGitInitHook(nullStderrFail)('/tmp/new-proj')).toThrow(
      /退出码 128/,
    );
  });
});

describe('createInstallHook 加固 (CREATE-P0-4)', () => {
  test('剥离 npm_execpath / npm_lifecycle_* 并对未装 bun (ENOENT) 给安装或 --no-install 指引', () => {
    const prevExec = process.env.npm_execpath;
    const prevEvent = process.env.npm_lifecycle_event;
    process.env.npm_execpath = '/fake/npm-cli.js';
    process.env.npm_lifecycle_event = 'create';
    try {
      let seenEnv: Record<string, string> = {};
      const spawner: HookSpawner = (_cmd, _args, opts) => {
        seenEnv = opts.env;
        return fakeResult({ status: 0 });
      };
      createInstallHook(spawner)('/tmp/new-proj');
      expect(seenEnv.npm_execpath).toBeUndefined();
      expect(seenEnv.npm_lifecycle_event).toBeUndefined();
    } finally {
      if (prevExec === undefined) delete process.env.npm_execpath;
      else process.env.npm_execpath = prevExec;
      if (prevEvent === undefined) delete process.env.npm_lifecycle_event;
      else process.env.npm_lifecycle_event = prevEvent;
    }

    const enoent = Object.assign(new Error('spawn bun ENOENT'), {
      code: 'ENOENT',
    });
    const missingBun: HookSpawner = () =>
      fakeResult({ status: null, error: enoent });
    const runNoFallback = createInstallHook(missingBun, () => null);
    expect(() => runNoFallback('/tmp/new-proj')).toThrow(/--no-install/);

    const attemptedCmds: string[] = [];
    const fallbackSpawner: HookSpawner = (cmd) => {
      attemptedCmds.push(cmd);
      if (cmd === '/isolated/runtime/bun') {
        return fakeResult({ status: 0 });
      }
      return fakeResult({ status: null, error: enoent });
    };
    const runWithFallback = createInstallHook(
      fallbackSpawner,
      () => '/isolated/runtime/bun',
    );
    expect(() => runWithFallback('/tmp/new-proj')).not.toThrow();
    expect(attemptedCmds).toContain('/isolated/runtime/bun');
  });

  test('Windows 未在绝对 PATH 命中 git/bun 时绝不向 spawner 传裸名 (R2-B03)', () => {
    const prevPath = process.env.PATH;
    const prevPath2 = process.env.Path;
    process.env.PATH = 'relative/dir';
    delete process.env.Path;
    try {
      const seen: string[] = [];
      const spySpawner: HookSpawner = (cmd) => {
        seen.push(cmd);
        return fakeResult({ status: 0 });
      };
      expect(() =>
        createGitInitHook(spySpawner, 'en', 'win32')('C:\\tmp\\demo'),
      ).toThrow(/git executable not found/i);
      expect(seen).toEqual([]);

      createInstallHook(
        spySpawner,
        () => 'C:\\runtime\\bun.exe',
        'en',
        true,
        'win32',
      )('C:\\tmp\\demo');
      expect(seen).toEqual(['C:\\runtime\\bun.exe']);
    } finally {
      if (prevPath === undefined) delete process.env.PATH;
      else process.env.PATH = prevPath;
      if (prevPath2 === undefined) delete process.env.Path;
      else process.env.Path = prevPath2;
    }
  });

  test('parseFlags 校验 --version 后未知参数与非首位 update --help, validateRepoUrl 拦截引号与非 HTTP (R2-B03/B10)', () => {
    expect('error' in parseFlags(['--version', '--unknown'], 'en')).toBe(true);
    expect('error' in parseFlags(['--yes', 'update', '--help'], 'en')).toBe(
      true,
    );
    expect(validateRepoUrl('ftp://example.com/a/b')).not.toBeNull();
    expect(validateRepoUrl("https://github.com/a/b'c")).not.toBeNull();
    expect(validateRepoUrl('https://github.com/a/b$(id)')).not.toBeNull();
  });
});

describe('generateProject 独立 {{SCOPE}} 替换与全量占位零残留 (CREATE-P0-6)', () => {
  test('模板中的孤立 {{SCOPE}} 被准确替换且零残留通过二道自检', async () => {
    const root = makeTmpRoot('create-clis-scope-gen-');
    createdRoots.push(root);
    const tpl = join(root, 'tpl');
    const target = join(root, 'out');
    mkdirSync(tpl, { recursive: true });
    writeFileSync(join(tpl, '.prettierrc'), '{"singleQuote": true}\n');
    writeFileSync(join(tpl, 'README.md'), 'Scope: {{SCOPE}}\nName: {{NAME}}\n');

    await expect(
      generateProject({
        templateDir: tpl,
        targetDir: target,
        vocabulary: {
          name: 'demo-app',
          scope: '@demo',
          binName: 'demo-app',
          owner: 'me',
          repoUrl: 'https://github.com/me/demo-app',
        },
        tier: 'standard',
        original: ORIGINAL,
      }),
    ).resolves.toEqual({ executed: [] });
  }, 30_000);

  test('NB-1: assertTargetAvailable 拒绝尾斜杠软链与祖先符号链接目录', () => {
    if (process.platform === 'win32') return;
    const root = makeTmpRoot('create-clis-sym-');
    createdRoots.push(root);
    const victim = join(root, 'victim');
    const link = join(root, 'link');
    mkdirSync(victim, { recursive: true });
    symlinkSync(victim, link);
    expect(() => assertTargetAvailable(`${link}/`, 'en')).toThrow(
      TargetRejectedError,
    );
    expect(() => assertTargetAvailable(join(link, 'new-proj'), 'en')).toThrow(
      TargetRejectedError,
    );
  });

  test('R10-B02: stripTrailingSepPreservingRoot 保留 Windows 盘符根与 UNC 根不退化为盘符相对路径 C:', () => {
    expect(stripTrailingSepPreservingRoot('C:\\', true)).toBe('C:\\');
    expect(stripTrailingSepPreservingRoot('C:/', true)).toBe('C:/');
    expect(stripTrailingSepPreservingRoot('C:\\\\\\', true)).toBe('C:\\');
    expect(stripTrailingSepPreservingRoot('\\\\srv\\share\\', true)).toBe(
      '\\\\srv\\share\\',
    );
    expect(stripTrailingSepPreservingRoot('C:\\demo\\', true)).toBe('C:\\demo');
    expect(stripTrailingSepPreservingRoot('/', false)).toBe('/');
    expect(stripTrailingSepPreservingRoot('/tmp/demo/', false)).toBe(
      '/tmp/demo',
    );
  });

  test('R11-B01: assertTargetAvailable 拒绝 nonexistent/../victim 折叠落入已有非空目录', () => {
    const root = makeTmpRoot('create-clis-dotdot-');
    createdRoots.push(root);
    const victim = join(root, 'victim');
    mkdirSync(victim, { recursive: true });
    writeFileSync(join(victim, 'README.md'), '# KEEP ME\n');
    expect(() =>
      assertTargetAvailable(`${root}/nonexistent/../victim`, 'en'),
    ).toThrow(TargetRejectedError);
  });

  test('R16-NB05: assertTargetAvailable 拒绝经由普通文件祖先的 <file>/../<out> 路径穿越', () => {
    const root = makeTmpRoot('create-clis-nondir-');
    createdRoots.push(root);
    const regularFile = join(root, 'regular-file');
    writeFileSync(regularFile, 'plain-file\n');
    expect(() =>
      assertTargetAvailable(`${regularFile}/../generated-proj`, 'en'),
    ).toThrow(TargetRejectedError);
  });
});
