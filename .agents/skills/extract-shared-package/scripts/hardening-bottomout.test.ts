import { afterAll, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { evaluateEssenceProposal } from './essence-gate.ts';
import { assertInsideRepo } from './fs-utils.ts';
import { extractModuleSpecifiers } from './import-parser.ts';
import {
  beginRoundCheckpoint,
  checkpointFilePath,
  rollbackRoundCheckpoint,
} from './ledger.ts';
import { countSloc, tokenizeSource } from './lexer.ts';
import { lintExtractedPackage } from './package-lint.ts';
import { lintReabsorbedTarget } from './reabsorb-lint.ts';
import { analyzeSourceFile } from './tokenizer.ts';
import { buildWorkspaceGraph } from './workspace-graph.ts';

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));
const CLI_PATH = join(SCRIPT_DIR, 'extract-loop.ts');

const createdRoots: string[] = [];

function makeWorkDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  createdRoots.push(dir);
  return dir;
}

function makeIsolatedEnv(home: string): Record<string, string> {
  return {
    ...(process.env as Record<string, string>),
    HOME: home,
    USERPROFILE: home,
    XDG_CONFIG_HOME: join(home, '.config'),
    APPDATA: join(home, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(home, 'AppData', 'Local'),
    EXTRACT_LEDGER_PATH: '',
  };
}

function writeJson(absPath: string, data: unknown): void {
  mkdirSync(dirname(absPath), { recursive: true });
  writeFileSync(absPath, `${JSON.stringify(data, null, 2)}\n`, 'utf8');
}

afterAll(() => {
  for (const dir of createdRoots) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 30_000);

describe('验底红军加固回归测试 [BO-1 ~ BO-2]', () => {
  test('[BO-1] assertInsideRepo 封死仓外软链目录内的相对悬空软链逃逸与反斜杠穿越', () => {
    const work = makeWorkDir('esp-bo1-');
    const repo = join(work, 'repo');
    const outside = join(work, 'outside');
    mkdirSync(join(repo, 'a'), { recursive: true });
    mkdirSync(join(outside, 'sub'), { recursive: true });
    symlinkSync(join(outside, 'sub'), join(repo, 'a', 'linkdir'));
    symlinkSync('../evil', join(outside, 'sub', 'dangling'));

    expect(() => assertInsideRepo(repo, 'a/linkdir/dangling', '--dir')).toThrow(
      /路径越界拒绝/,
    );
    expect(() =>
      assertInsideRepo(repo, 'packages\\..\\..\\outside', '--dir'),
    ).toThrow(/路径越界拒绝/);
    expect(() => assertInsideRepo(repo, '\\etc\\passwd', '--dir')).toThrow(
      /路径越界拒绝/,
    );
    expect(assertInsideRepo(repo, 'packages\\ok\\src', '--dir')).toBe(
      'packages/ok/src',
    );
  });

  test('[BO-2] essence-gate 允许合法 _/. npm 包名并拦下划线/点号垃圾桶词; package-lint 拒空 name、兼容嵌套 exports 与 JSONC 注释 paths', () => {
    const work = makeWorkDir('esp-bo2-');
    const repo = join(work, 'repo');
    writeJson(join(repo, 'package.json'), {
      name: 'root',
      workspaces: ['packages/*'],
    });
    writeJson(join(repo, 'packages/a/package.json'), {
      name: '@my_org/alpha',
      bin: { alpha: './bin.js' },
    });
    writeJson(join(repo, 'packages/b/package.json'), {
      name: '@my_org/beta',
      bin: { beta: './bin.js' },
    });
    writeJson(join(repo, 'packages/empty-bin/package.json'), {
      name: '@my_org/empty-bin',
      private: true,
      bin: { broken: '   ' },
    });

    const graph = buildWorkspaceGraph(repo);
    const emptyBinNode = graph.packages.find(
      (p) => p.name === '@my_org/empty-bin',
    );
    expect(emptyBinNode?.kind).toBe('private-lib');

    const validRes = evaluateEssenceProposal(graph, {
      packageName: '@my_org/http.client',
      description: 'Zero-dependency HTTP request retry client with backoff',
      consumers: ['@my_org/alpha', '@my_org/beta'],
      exportedSymbols: ['requestWithRetry'],
    });
    expect(validRes.passed).toBe(true);

    const junkRes = evaluateEssenceProposal(graph, {
      packageName: '@my_org/http_utils',
      description: 'Zero-dependency HTTP request retry client with backoff',
      consumers: ['@my_org/alpha', '@my_org/beta'],
      exportedSymbols: ['requestWithRetry'],
    });
    expect(junkRes.passed).toBe(false);
    expect(junkRes.violations.some((v) => v.includes('utils'))).toBe(true);

    // 缺失 name 的包必须被 package-lint 拒绝, 不可跳过全部校验
    mkdirSync(join(repo, 'packages/unnamed/src'), { recursive: true });
    writeJson(join(repo, 'packages/unnamed/package.json'), {
      private: true,
      clisRole: 'shared-lib',
      sideEffects: false,
      type: 'module',
      main: './dist/index.js',
      types: './dist/index.d.ts',
      exports: {
        '.': { types: './dist/index.d.ts', default: './dist/index.js' },
      },
      files: ['dist'],
      scripts: { build: 'echo', typecheck: 'echo', test: 'echo' },
    });
    writeJson(join(repo, 'packages/unnamed/tsconfig.build.json'), {
      compilerOptions: { paths: {}, noEmitOnError: true },
    });
    writeFileSync(join(repo, 'packages/unnamed/src/index.ts'), 'export {};\n');
    writeFileSync(
      join(repo, 'packages/unnamed/src/index.test.ts'),
      'export {};\n',
    );
    writeFileSync(join(repo, 'packages/unnamed/README.md'), '# unnamed\n');
    const unnamedLint = lintExtractedPackage(repo, graph, 'packages/unnamed');
    expect(unnamedLint.passed).toBe(false);
    expect(unnamedLint.violations.some((v) => v.includes('非空 name'))).toBe(
      true,
    );

    // 嵌套 conditional exports + 被注释掉的 tsconfig paths 应正常放行, 但混入 ./src/ 必须拒绝
    mkdirSync(join(repo, 'packages/nested-lib/src'), { recursive: true });
    mkdirSync(join(repo, 'node_modules/@my_org'), { recursive: true });
    symlinkSync(
      join(repo, 'packages/nested-lib'),
      join(repo, 'node_modules/@my_org/nested.lib'),
    );
    writeFileSync(
      join(repo, 'tsconfig.json'),
      '{\n  "compilerOptions": {\n    // "paths": { "@my_org/other": ["x"] }\n    "strict": true\n  }\n}\n',
    );
    writeJson(join(repo, 'packages/nested-lib/package.json'), {
      name: '@my_org/nested.lib',
      private: true,
      clisRole: 'shared-lib',
      sideEffects: false,
      type: 'module',
      main: './dist/index.js',
      types: './dist/index.d.ts',
      exports: {
        '.': {
          import: {
            types: './dist/index.d.ts',
            default: './dist/index.js',
          },
        },
      },
      files: ['dist'],
      scripts: { build: 'echo', typecheck: 'echo', test: 'echo' },
    });
    writeJson(join(repo, 'packages/nested-lib/tsconfig.build.json'), {
      compilerOptions: { paths: {}, noEmitOnError: true },
    });
    writeFileSync(
      join(repo, 'packages/nested-lib/src/index.ts'),
      'export const ok = 1;\n',
    );
    writeFileSync(
      join(repo, 'packages/nested-lib/src/index.test.ts'),
      'export {};\n',
    );
    writeFileSync(join(repo, 'packages/nested-lib/README.md'), '# nested\n');

    const graph2 = buildWorkspaceGraph(repo);
    const nestedOk = lintExtractedPackage(repo, graph2, 'packages/nested-lib');
    expect(nestedOk.passed).toBe(true);

    // 偷塞源码分支 ./src/index.ts 时必须拦截
    writeJson(join(repo, 'packages/nested-lib/package.json'), {
      name: '@my_org/nested.lib',
      private: true,
      clisRole: 'shared-lib',
      sideEffects: false,
      type: 'module',
      main: './dist/index.js',
      types: './dist/index.d.ts',
      exports: {
        '.': {
          types: './dist/index.d.ts',
          default: './dist/index.js',
          import: './src/index.ts',
        },
      },
      files: ['dist'],
      scripts: { build: 'echo', typecheck: 'echo', test: 'echo' },
    });
    const nestedLeak = lintExtractedPackage(
      repo,
      graph2,
      'packages/nested-lib',
    );
    expect(nestedLeak.passed).toBe(false);
  });
});

describe('验底红军加固回归测试 [BO-3 ~ BO-4]', () => {
  test('[BO-3/BO-4] 词法器处理 BOM+hashbang、属性名关键字除法与 export * as default / require() 及 reabsorb-lint 围栏', () => {
    const bomSrc = "\uFEFF#!/usr/bin/env node\nimport { a } from './x';\n";
    const bomTokens = tokenizeSource(bomSrc);
    expect(bomTokens[0]?.value).toBe('import');
    expect(extractModuleSpecifiers(bomTokens)).toContain('./x');
    expect(countSloc(bomSrc)).toBe(1);

    const divTokens = tokenizeSource(
      'const r = a.default / 2 + b.return / 3;\n',
    );
    expect(divTokens.some((t) => t.kind === 'regex')).toBe(false);

    const specSrc = [
      "export * as default from './ns.ts';",
      "const fs = require('node:fs');",
      "const p = require.resolve('@s/old');",
      "const skip = obj.require('@s/not-a-dep');",
    ].join('\n');
    const specs = extractModuleSpecifiers(tokenizeSource(specSrc));
    expect(specs).toContain('./ns.ts');
    expect(specs).toContain('node:fs');
    expect(specs).toContain('@s/old');
    expect(specs).not.toContain('@s/not-a-dep');

    // 验证 analyzeSourceFile 剥离 `export * as default from` 不进入可执行体
    const work = makeWorkDir('esp-bo3-');
    const repo = join(work, 'repo');
    writeJson(join(repo, 'package.json'), {
      name: 'root',
      workspaces: ['packages/app', 'packages/old'],
    });
    writeJson(join(repo, 'packages/app/package.json'), {
      name: '@s/app',
      bin: { app: 'bin.js' },
    });
    mkdirSync(join(repo, 'packages/app/src/mod'), { recursive: true });
    mkdirSync(join(repo, 'scripts'), { recursive: true });
    writeFileSync(
      join(repo, 'packages/app/src/index.ts'),
      "import { run } from './mod/index.ts';\nconst x = require('@s/old');\nexport { run, x };\n",
    );
    writeFileSync(
      join(repo, 'packages/app/src/mod/index.ts'),
      "import { something } from '@s/app';\nexport function run(a: number): number {\n  const b = a + 1;\n  const c = b + 2;\n  const d = c + 3;\n  return d + Number(Boolean(something));\n}\n",
    );
    writeFileSync(
      join(repo, 'packages/app/src/mod/index.test.ts'),
      'export {};\n',
    );
    writeFileSync(
      join(repo, 'scripts/ci.ts'),
      "import { old } from '@s/old';\nconsole.log(old);\n",
    );

    const graph = buildWorkspaceGraph(repo);
    const analyzed = analyzeSourceFile(
      graph.packages[0]!,
      'packages/app/src/re.ts',
      "export * as default from './ns.ts';\n",
    );
    expect(analyzed.relativeImports).toContain('./ns.ts');
    expect(analyzed.fileShingles.length).toBe(0);

    const rl = lintReabsorbedTarget(repo, graph, '@s/old', 'packages/old', {
      intoPath: 'packages/app/src/mod',
    });
    expect(rl.passed).toBe(false);
    expect(
      rl.violations.some((v) => v.includes('根 package.json workspaces')),
    ).toBe(true);
    expect(rl.violations.some((v) => v.includes('scripts/ci.ts'))).toBe(true);
    expect(
      rl.violations.some((v) => v.includes('packages/app/src/index.ts')),
    ).toBe(true);
    expect(
      rl.violations.some((v) => v.includes('通过包名反向引用宿主消费包')),
    ).toBe(true);
  });
});

describe('验底红军加固回归测试 [BO-5]', () => {
  test('[BO-5] 损坏活跃检查点不被静默绕过; 回滚不误删既有同名测试且恢复根 package.json; 拒绝纯空白必填参数', () => {
    const work = makeWorkDir('esp-bo5-');
    const home = join(work, 'home');
    const repo = join(work, 'repo');
    mkdirSync(home, { recursive: true });
    mkdirSync(join(repo, 'packages/old/src'), { recursive: true });
    mkdirSync(join(repo, 'packages/app/src'), { recursive: true });

    const rootPkgContent = `${JSON.stringify({ name: 'root', workspaces: ['packages/app', 'packages/old'] }, null, 2)}\n`;
    writeFileSync(join(repo, 'package.json'), rootPkgContent, 'utf8');
    writeJson(join(repo, 'packages/old/package.json'), {
      name: '@s/old',
      private: true,
      clisRole: 'shared-lib',
    });
    writeFileSync(
      join(repo, 'packages/old/src/index.ts'),
      'export const oldVal = 1;\n',
    );
    writeJson(join(repo, 'packages/app/package.json'), {
      name: '@s/app',
      bin: { app: 'bin.js' },
    });
    writeFileSync(
      join(repo, 'packages/app/src/index.ts'),
      'export const appVal = 2;\n',
    );

    // 既有同名伴生测试文件必须被回滚保护而不是误删
    const preExistingTest = join(repo, 'packages/app/src/mod.test.ts');
    const preTestContent = '// pre-existing test must survive rollback\n';
    writeFileSync(preExistingTest, preTestContent, 'utf8');

    const env = makeIsolatedEnv(home);
    const runCli = (args: string[]) =>
      spawnSync('bun', [CLI_PATH, ...args], {
        encoding: 'utf8',
        env,
        timeout: 20_000,
        stdio: ['ignore', 'pipe', 'pipe'],
      });

    // 拒绝纯空白必填参数
    const blankRes = runCli([
      'begin-round',
      '--repo',
      repo,
      '--name',
      '   ',
      '--dir',
      'packages/new-lib',
    ]);
    expect(blankRes.status).toBe(2);

    // 开启 reabsorb 轮次 -> 篡改根 package.json 与既有测试 + 创建新目标与新伴生测试 -> 回滚
    const beginRes = runCli([
      'begin-round',
      '--repo',
      repo,
      '--mode',
      'reabsorb',
      '--name',
      '@s/old',
      '--dir',
      'packages/old',
      '--into',
      'packages/app/src/mod.ts',
    ]);
    expect(beginRes.status).toBe(0);
    const cp = JSON.parse(beginRes.stdout) as { roundId: string };

    writeFileSync(
      join(repo, 'package.json'),
      JSON.stringify({ name: 'root', workspaces: ['packages/app'] }),
    );
    writeFileSync(preExistingTest, '// modified during failed round\n');
    writeFileSync(
      join(repo, 'packages/app/src/mod.ts'),
      'export const m = 1;\n',
    );
    writeFileSync(
      join(repo, 'packages/app/src/mod.spec.ts'),
      '// newly created spec should be cleaned\n',
    );

    const rbRes = runCli([
      'rollback-round',
      '--repo',
      repo,
      '--round',
      cp.roundId,
    ]);
    expect(rbRes.status).toBe(0);
    expect(readFileSync(join(repo, 'package.json'), 'utf8')).toBe(
      rootPkgContent,
    );
    expect(existsSync(preExistingTest)).toBe(true);
    expect(readFileSync(preExistingTest, 'utf8')).toBe(preTestContent);
    expect(existsSync(join(repo, 'packages/app/src/mod.ts'))).toBe(false);
    expect(existsSync(join(repo, 'packages/app/src/mod.spec.ts'))).toBe(false);

    // 损坏活跃检查点 JSON 时, 省略 --round 的 verify-reabsorb / verify-round 必须明确报错 (不可静默绕过)
    const prevHome = process.env.HOME;
    const prevUser = process.env.USERPROFILE;
    const prevLedger = process.env.EXTRACT_LEDGER_PATH;
    process.env.HOME = home;
    process.env.USERPROFILE = home;
    process.env.EXTRACT_LEDGER_PATH = '';
    try {
      const cp2 = beginRoundCheckpoint(
        repo,
        '@s/old',
        'packages/old',
        [],
        'reabsorb',
        'packages/app/src/mod.ts',
      );
      writeFileSync(
        checkpointFilePath(repo, cp2.roundId),
        '{corrupt-json',
        'utf8',
      );
      rmSync(join(repo, 'packages/old'), { recursive: true, force: true });

      const vrReabsorb = runCli([
        'verify-reabsorb',
        '--repo',
        repo,
        '--name',
        '@s/old',
        '--dir',
        'packages/old',
        '--unused',
        '--skip-ci',
      ]);
      expect(vrReabsorb.status).toBe(1);
      expect(vrReabsorb.stderr).toContain('检查点文件损坏');

      const vrRound = runCli([
        'verify-round',
        '--repo',
        repo,
        '--dir',
        'packages/old',
        '--skip-ci',
      ]);
      expect(vrRound.status).toBe(1);
      expect(vrRound.stderr).toContain('检查点文件损坏');

      // 清理活跃检查点后确认 rollbackRoundCheckpoint 仍可正常抛损坏错误
      expect(() => rollbackRoundCheckpoint(repo, cp2.roundId)).toThrow(
        /检查点文件损坏/,
      );
    } finally {
      if (prevHome === undefined) delete process.env.HOME;
      else process.env.HOME = prevHome;
      if (prevUser === undefined) delete process.env.USERPROFILE;
      else process.env.USERPROFILE = prevUser;
      if (prevLedger === undefined) delete process.env.EXTRACT_LEDGER_PATH;
      else process.env.EXTRACT_LEDGER_PATH = prevLedger;
    }
  }, 30_000);
});
