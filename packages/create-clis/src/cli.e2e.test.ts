/**
 * create-clis 端到端契约 (TDD 驱动件: 本文件先行, 驱动 src/generate.ts 与 src/cli.ts 接线)。
 *
 * 夹具取真实模板资产: 模块加载时经 buildTemplate 现场产出到独占临时目录, 经环境变量
 * (CREATE_CLIS_TEMPLATE_DIR) 注入给 CLI 子进程 —— 不造小夹具, 免与真实资产漂移, 也不写
 * 工作区 (每次运行都是新鲜产物)。断言面覆盖生成全链 (收集 → 复制 → 裁剪 → 替换 → 格式化
 * 收口 → 自检 → 收尾) 与失败路径 (非空拒绝 / 取消 / 旗标非法); 同一批用例参数化跑 bun 与
 * node 两个载体。交互以管道 stdin 覆盖 (createPromptIO 的缓冲 / EOF 行为), 一律不真跑依赖
 * 安装 (--no-install), git init 仅专门用例执行。
 */
import { afterAll, afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { makeTmpRoot } from '../../../scripts/lib/tmp-root.ts';
import { buildTemplate } from '../scripts/build-template.ts';
import { REPO_ROOT } from '../scripts/template-manifest.ts';
import { TEMPLATE_VOCABULARY } from './render.ts';
import {
  ORIGINAL,
  defaultTemplateDir,
  listTemplateFiles,
} from './template-snapshot.ts';

const CLI = fileURLToPath(new URL('./cli.ts', import.meta.url));
const RUNNERS = ['bun', 'node'];

/** 非交互生成的标准变量 (五变量全给, 免进交互); 各用例按需拼接档位与收尾旗标 */
const VARIABLES = Object.entries({
  '--name': 'demo-tool',
  '--scope': '@demo',
  '--bin': 'dt',
  '--owner': 'demouser',
  '--repo': 'https://github.com/demouser/demo-tool',
}).flatMap(([flag, value]) => [flag, value]);

/** core 档 (多档用例的缺省档) */
const CORE = ['--tier', 'core'];

/** 跳过全部收尾动作 (e2e 不真跑依赖安装; git init 仅专门用例执行) */
const NO_HOOKS = ['--no-git', '--no-install'];

/** 子进程时限: 生成含全树 prettier 收口, 阈值给足防慢机误判; 交互死锁由它兜底 */
const TIMEOUT_MS = 120_000;

/** 生成物内路径存在性 (用例高频断言面) */
const has = (root: string, rel: string): boolean => existsSync(join(root, rel));

/** 读生成物内文件文本 (用例高频读取面) */
const readAt = (root: string, rel: string): string =>
  readFileSync(join(root, rel), 'utf8');

/** 在生成物根跑一次闸门清单 --help (摘除面越界的实物兜底: 步骤表闭合 / 括号配平) */
const ciHelpAt = (cwd: string): ReturnType<typeof spawnSync> =>
  spawnSync('bun', ['scripts/ci.ts', '--help'], {
    cwd,
    encoding: 'utf8',
    timeout: TIMEOUT_MS,
  });

/** 真实模板夹具: 现场经 buildTemplate 产出 (CLI 输入即构建链的真实产物形态) */
const TEMPLATE_ROOT = makeTmpRoot('create-clis-e2e-tpl-');
const TEMPLATE_DIR = join(TEMPLATE_ROOT, 'template');
buildTemplate({
  repoRoot: REPO_ROOT,
  outDir: TEMPLATE_DIR,
  original: ORIGINAL,
});

afterAll(
  () =>
    rmSync(TEMPLATE_ROOT, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 100,
    }),
  TIMEOUT_MS,
);

/** 变量零残留判据 (与引擎同源): 五个占位形态 + 裸 slug 组合形态 */
const PLACEHOLDER_FORMS = [
  ...Object.values(TEMPLATE_VOCABULARY),
  '{{OWNER}}/{{NAME}}',
].filter((form): form is string => typeof form === 'string');

/** 原项目词汇判据: 生成物不得再出现本仓任一无歧义复合形态 */
const ORIGINAL_FORMS = [
  ...(ORIGINAL.compoundOnly === true
    ? [
        `packages/${ORIGINAL.name}-cli`,
        `packages/${ORIGINAL.name}/`,
        `${ORIGINAL.name}-cli`,
        `bin/${ORIGINAL.binName}`,
        `${ORIGINAL.binName}: `,
      ]
    : [ORIGINAL.name, ORIGINAL.binName]),
  ORIGINAL.scope,
  ORIGINAL.owner,
  ORIGINAL.repoUrl,
  ORIGINAL.author ?? '',
].filter((form) => form.length > 0);

const createdRoots: string[] = [];
afterEach(() => {
  for (const root of createdRoots.splice(0)) {
    rmSync(root, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 100,
    });
  }
}, TIMEOUT_MS);

/** 建一个用例工作区: home 作为隔离 HOME, target 作为生成目标 (basename 即项目名) */
function makeCase(label: string): { home: string; target: string } {
  const root = makeTmpRoot(`create-clis-e2e-${label}-`);
  createdRoots.push(root);
  const home = join(root, 'home');
  mkdirSync(home, { recursive: true });
  return { home, target: join(root, 'proj') };
}

/** 跑一次接线后的 CLI (真实模板经环境变量注入; 隔离 HOME / USERPROFILE / GIT_CONFIG_GLOBAL 防宿主 git 配置泄漏) */
function runCli(
  runner: string,
  args: string[],
  options: { home: string; input?: string },
): { status: number | null; stdout: string; stderr: string } {
  const { status, stdout, stderr } = spawnSync(runner, [CLI, ...args], {
    encoding: 'utf8',
    env: {
      ...(process.env as Record<string, string>),
      HOME: options.home,
      USERPROFILE: options.home,
      GIT_CONFIG_GLOBAL: join(options.home, '.gitconfig'),
      CREATE_CLIS_TEMPLATE_DIR: TEMPLATE_DIR,
    },
    input: options.input,
    timeout: TIMEOUT_MS,
  });
  return { status, stdout: stdout ?? '', stderr: stderr ?? '' };
}

/** 以 --yes 零交互跑一次生成 (先写隔离 HOME 的 git 全局配置, 供 owner 默认值取用) */
function runYes(
  runner: string,
  target: string,
  home: string,
  extra: string[],
): ReturnType<typeof runCli> {
  writeFileSync(join(home, '.gitconfig'), '[user]\n\tname = demo-user\n');
  return runCli(runner, [target, '--yes', ...extra], { home });
}

/** 全树零残留断言: 路径与内容都不得含给定形态, 命中即携文件与形态名失败 */
function expectNoForm(target: string, forms: readonly string[]): void {
  for (const rel of listTemplateFiles(target)) {
    expect(
      forms.filter((f) => rel.includes(f)),
      `${rel} 路径残留形态`,
    ).toEqual([]);
    const text = readAt(target, rel);
    expect(
      forms.filter((f) => text.includes(f)),
      `${rel} 内容残留形态`,
    ).toEqual([]);
  }
}

/** core 档生成物的结构断言: 骨架与两包槽位落位 (bin 名与包目录名均已代入), 增强档 / 标准档装备已摘除 */
function expectCoreStructure(target: string): void {
  for (const file of [
    '.gitignore',
    '.npmrc',
    '.prettierrc',
    'package.json',
    'scripts/ci.ts',
    'packages/demo-tool/package.json',
    'packages/demo-tool/src/index.ts',
    'packages/demo-tool-cli/package.json',
    'packages/demo-tool-cli/bin/dt.mjs',
    'packages/demo-tool-cli/bin/dt',
    'packages/demo-tool-cli/src/cli.ts',
  ]) {
    expect(existsSync(join(target, file)), `${file} 应存在`).toBe(true);
  }
  // 载体还原 (TD-05 的生成侧半边): 随包载体名一个都不许漏进生成物 (单行 for 体为行数余量)
  for (const carrier of ['_gitignore', '_npmrc'])
    expect(existsSync(join(target, carrier)), carrier).toBe(false);
  expect(existsSync(join(target, 'scripts/transcription'))).toBe(false);
  expect(existsSync(join(target, 'docs/transcription'))).toBe(false);
  expect(existsSync(join(target, 'packages/demo-tool/docs'))).toBe(false);
  expect(existsSync(join(target, 'docs/designs/tech-debt.md'))).toBe(false);
  expect(readAt(target, 'docs/README.md')).not.toContain(
    'transcription/README.md',
  );
  expect(readAt(target, 'docs/README.md')).not.toContain('coverage.md');
  expect(readAt(target, '.github/PULL_REQUEST_TEMPLATE.md')).not.toContain(
    'conformance suite',
  );
  for (const cfg of [
    'tsconfig.json',
    '.oxlintrc.json',
    '.prettierignore',
    'bunfig.toml',
    '.gitignorerc.json',
    '.gitignore',
  ]) {
    expect(
      readAt(target, cfg),
      `${cfg} 不应残留 transcription 路径`,
    ).not.toContain('scripts/transcription/');
  }
}

/** 替换面抽样: 根包与 API 包的词汇落位 (全树零残留由 expectNoForm 背书) */
function expectVocabularyApplied(target: string): void {
  const rootPkg = readAt(target, 'package.json');
  expect(rootPkg).toContain('"name": "demo-tool-monorepo"');
  expect(rootPkg).toContain('"author": "demouser');
  const apiPkg = readAt(target, 'packages/demo-tool/package.json');
  expect(apiPkg).toContain('"name": "@demo/demo-tool"');
}

/**
 * 根 package.json 的悬空脚本断言 (廉价兜底): 每条 script 命令里出现的 `scripts/...` 路径都
 * 必须在生成物里实存。裁剪摘除机制件目录时若漏摘挂在根包上的脚本 (如 standard / core 档的
 * conformance), 生成物会留下一条实跑必死的入口; 结构断言抓不到, 本断言抓得到。
 */
function expectRootScriptsResolve(target: string): void {
  const pkg = JSON.parse(readAt(target, 'package.json')) as {
    scripts: Record<string, string>;
  };
  for (const [name, command] of Object.entries(pkg.scripts)) {
    for (const [referenced] of command.matchAll(/scripts\/[A-Za-z0-9._/-]+/g)) {
      expect(has(target, referenced), `script ${name} 悬空`).toBe(true);
    }
  }
}

/** next steps 三步断言: 进入目录 / ci 验证 / 文档总索引 (生成物实存入口, 非本仓的定位文档) */
function expectNextSteps(stdout: string, target: string): void {
  expect(stdout).toContain('已生成');
  expect(stdout).toContain(target);
  expect(stdout).toContain('bun run ci');
  expect(stdout).toContain('docs/README.md');
}

for (const runner of RUNNERS) {
  const available = spawnSync(runner, ['--version']).status === 0;
  defineScaffoldCases(runner, available);
  defineWiringCases(runner, available);
  defineFlagCases(runner, available);
}

/** 生成与交付面: 结构 / 裁剪 / 替换 / 零残留 / next steps (逐 runner 注册) */
function defineScaffoldCases(runner: string, available: boolean): void {
  describe(`create-clis e2e [${runner}] 生成面`, () => {
    test.skipIf(!available)(
      'core 档非交互生成: 结构完整 + 裁剪生效 + 零残留 + next steps',
      () => {
        const { home, target } = makeCase('core');
        const result = runCli(
          runner,
          [target, ...VARIABLES, '--tier', 'core', ...NO_HOOKS],
          { home },
        );
        expect(result.status, `应退 0: ${result.stderr}`).toBe(0);

        expectCoreStructure(target);
        expectVocabularyApplied(target);
        // 根包脚本零悬空: core 档摘了 conformance 套件, 根包不得再挂它的入口
        expectRootScriptsResolve(target);
        // 零残留: 全树无占位形态、无原项目词汇
        expectNoForm(target, [...PLACEHOLDER_FORMS, ...ORIGINAL_FORMS]);
        // 收尾旗标: 不建仓库、不装依赖
        expect(has(target, '.git')).toBe(false);
        expect(has(target, 'node_modules')).toBe(false);
        expectNextSteps(result.stdout, target);
      },
      TIMEOUT_MS,
    );
  });
}

/** 交互与收尾面: 收集 / 取消 / git init / 非空拒绝 (逐 runner 注册) */
function defineWiringCases(runner: string, available: boolean): void {
  describe(`create-clis e2e [${runner}] 交互与收尾面`, () => {
    test.skipIf(!available)(
      '目标目录: 空目录放行 / 非空拒绝且不覆盖',
      () => {
        // 空目录: 属可用目标, 内容落进既有目录 (不是嵌套成 target/<name>/...)
        const empty = makeCase('empty-dir');
        mkdirSync(empty.target, { recursive: true });
        const ok = runCli(
          runner,
          [empty.target, ...VARIABLES, '--tier', 'core', ...NO_HOOKS],
          { home: empty.home },
        );
        expect(ok.status, `空目录应放行: ${ok.stderr}`).toBe(0);
        expect(has(empty.target, 'package.json')).toBe(true);

        // 非空: 拒绝且不覆盖 (原文件原样在, 也没有任何生成物混入)
        const { home, target } = makeCase('occupied');
        mkdirSync(target, { recursive: true });
        writeFileSync(join(target, 'keep.txt'), 'keep-me\n');
        const result = runCli(
          runner,
          [target, ...VARIABLES, '--tier', 'core', ...NO_HOOKS],
          { home },
        );
        expect(result.status, `应退非零: ${result.stderr}`).not.toBe(0);
        expect(result.stderr).toContain('非空');
        // 拒绝发生在写入之前: 不得把用户自己的目录谎报为半成品
        expect(result.stderr).not.toContain('半成品');
        expect(readAt(target, 'keep.txt')).toBe('keep-me\n');
        expect(listTemplateFiles(target)).toEqual(['keep.txt']);
      },
      TIMEOUT_MS,
    );

    test.skipIf(!available)(
      '--yes 零交互: 全默认派生 (owner 取隔离 HOME 的 git user.name)',
      () => {
        const { home, target } = makeCase('yes');
        const result = runYes(runner, target, home, [...CORE, ...NO_HOOKS]);

        expect(result.status, `应退 0: ${result.stderr}`).toBe(0);
        // 项目名取目标目录 basename; 单段名不缩写; owner / repo 由默认链派生
        const rootPkg = readAt(target, 'package.json');
        expect(rootPkg).toContain('"name": "proj-monorepo"');
        expect(rootPkg).toContain('"author": "demo-user');
        const apiPkg = readAt(target, 'packages/proj/package.json');
        expect(apiPkg).toContain('"directory": "packages/proj"');
        expect(apiPkg).toContain(
          '"homepage": "https://github.com/demo-user/proj/tree/main/packages/proj#readme"',
        );
      },
      TIMEOUT_MS,
    );

    test.skipIf(!available)(
      '默认收尾: git init 执行, 产物是可独立建仓的目录',
      () => {
        const { home, target } = makeCase('git-init');
        const result = runYes(runner, target, home, [...CORE, '--no-install']);

        expect(result.status, `应退 0: ${result.stderr}`).toBe(0);
        expect(existsSync(join(target, '.git'))).toBe(true);
      },
      TIMEOUT_MS,
    );

    test.skipIf(!available)(
      '管道 stdin: 逐问收集 (缓冲 / 默认值) 后生成',
      () => {
        const { home, target } = makeCase('piped');
        // 位置参数已回填项目名, 四问依次为 scope / bin / owner / repo
        const result = runCli(
          runner,
          [target, '--tier', 'core', '--no-git', '--no-install'],
          { home, input: '@piped\n\npipedowner\n\n' },
        );

        expect(result.status, `应退 0: ${result.stderr}`).toBe(0);
        const apiPkg = readAt(target, 'packages/proj/package.json');
        expect(apiPkg).toContain('"name": "@piped/proj"');
        expect(has(target, 'packages/proj-cli/bin/proj.mjs')).toBe(true);
      },
      TIMEOUT_MS,
    );

    test.skipIf(!available)(
      '管道 stdin 立即 EOF: 折算取消, 提示后非零退出且无产物',
      () => {
        const { home, target } = makeCase('cancelled');
        const result = runCli(
          runner,
          [target, '--tier', 'core', '--no-git', '--no-install'],
          { home, input: '' },
        );

        expect(result.status).not.toBe(0);
        expect(`${result.stdout}${result.stderr}`).toContain('已取消');
        expect(existsSync(target)).toBe(false);
      },
      TIMEOUT_MS,
    );
  });
}

/** 旗标与档位面: 参数错误 / help / -- 行为 / 档位裁剪 (逐 runner 注册) */
function defineFlagCases(runner: string, available: boolean): void {
  describe(`create-clis e2e [${runner}] 旗标与档位面`, () => {
    test.skipIf(!available)(
      '旗标非法: 报因退非零且未生成',
      () => {
        const { home, target } = makeCase('bad-flag');
        // 注: `--` 是否到达 argv 随载体而异 (bun 直跑剥离, node 原样传入; npm create 场景由 npm 剥离), 不在此断言
        const cases: { args: string[]; reason: string }[] = [
          { args: ['--bogus'], reason: '未知旗标' },
          { args: ['--tier', 'ultimate'], reason: '--tier' },
          { args: [target, '--name', 'BadName'], reason: 'kebab-case' },
        ];
        for (const { args, reason } of cases) {
          const result = runCli(runner, [...args, '--yes'], { home });
          expect(result.status, `应退非零: ${args.join(' ')}`).not.toBe(0);
          expect(result.stderr).toContain(reason);
        }
        expect(existsSync(target)).toBe(false);
      },
      TIMEOUT_MS,
    );

    // 注: `--help` 的先行拦截与用法打印由 cli.smoke.test.ts 覆盖 (双载体秒级冒烟), 不在此重复

    test.skipIf(!available)(
      'full 档: 增强档装备保留',
      () => {
        const { home, target } = makeCase('full');
        const result = runCli(
          runner,
          [target, ...VARIABLES, '--tier', 'full', ...NO_HOOKS],
          { home },
        );

        expect(result.status, `应退 0: ${result.stderr}`).toBe(0);
        const kitFile = 'scripts/transcription/run-conformance.ts';
        expect(has(target, kitFile)).toBe(true);
        expect(has(target, 'docs/transcription/README.md')).toBe(true);
        expect(
          has(target, 'packages/demo-tool/docs/protocol/behavior-contract.md'),
        ).toBe(true);
        expect(has(target, 'docs/designs/tech-debt.md')).toBe(true);
        const fullDocsIndex = readAt(target, 'docs/README.md');
        expect(fullDocsIndex).toContain('transcription/README.md');
        expect(fullDocsIndex).toContain(
          '../packages/demo-tool/docs/protocol/behavior-contract.md',
        );
        expect(fullDocsIndex).toContain(
          '../packages/demo-tool/docs/protocol/conformance/coverage.md',
        );
        expect(result.stdout).toContain('packages/demo-tool/docs/protocol/');
        expect(result.stdout).toContain('开箱');
        expect(result.stdout).not.toContain('会红');
        // 根包脚本零悬空 + 闸门清单仍可跑: 摘除面不越界 (full 档保留 conformance 套件)
        expectRootScriptsResolve(target);
        const help = ciHelpAt(target);
        expect(help.status, `full 档 ci --help 应退 0: ${help.stderr}`).toBe(0);
        if (runner === 'bun') {
          for (const cmd of [
            ['scripts/lint-doc-references.ts'],
            ['scripts/transcription/validate-coverage.ts'],
            ['scripts/transcription/make-mutants.ts', '--check-anchors'],
            ['scripts/transcription/run-diff-fuzz.ts', '--all-products'],
            [
              'scripts/transcription/run-conformance.ts',
              '--all-products',
              '--runtime',
              'bun',
            ],
          ]) {
            const check = spawnSync('bun', cmd, {
              cwd: target,
              encoding: 'utf8',
              timeout: TIMEOUT_MS,
            });
            expect(
              check.status,
              `full 档生成物直跑 ${cmd.join(' ')} 应退 0:\n${check.stdout}${check.stderr}`,
            ).toBe(0);
          }
        }
      },
      TIMEOUT_MS,
    );

    test.skipIf(!available)(
      '缺省档位 standard: 增强档摘除, 标准档册子保留',
      () => {
        const { home, target } = makeCase('standard');
        const result = runYes(runner, target, home, NO_HOOKS);

        expect(result.status, `应退 0: ${result.stderr}`).toBe(0);
        expect(has(target, 'scripts/transcription')).toBe(false);
        expect(has(target, 'docs/transcription')).toBe(false);
        expect(has(target, 'packages/proj/docs')).toBe(false);
        expect(has(target, 'docs/designs/tech-debt.md')).toBe(true);
        expect(readAt(target, 'docs/README.md')).not.toContain(
          'transcription/README.md',
        );
        expect(
          readAt(target, '.github/PULL_REQUEST_TEMPLATE.md'),
        ).not.toContain('conformance suite');
        // 缺省档同样不得留下 conformance 悬空脚本 (I-3 的 standard 侧)
        expectRootScriptsResolve(target);
      },
      TIMEOUT_MS,
    );
  });
}

/** 模块与产物面: 模板定位 + 格式化收口验收 (与生成物 ci 的 format-check 步骤同口径) */
describe('模块与产物面', () => {
  test('默认模板目录指向包内 assets/template', () => {
    const dir = defaultTemplateDir();
    expect(dir.endsWith(join('assets', 'template'))).toBe(true);
  });

  test(
    'core 档产物过 bun fmt --check (零依赖直跑, 钉住 Prettier 收口与 Bun fmt 同口径)',
    () => {
      const { home, target } = makeCase('format');
      const generated = runCli(
        'bun',
        [target, ...VARIABLES, '--tier', 'core', ...NO_HOOKS],
        { home },
      );
      expect(generated.status, `应退 0: ${generated.stderr}`).toBe(0);

      // 生成物 format-check 改用 Bun 原生 fmt, 无需安装 node_modules 即可直接按产物
      // 自带的 .prettierrc / .prettierignore 验收 Prettier 收口产出是否 0 差异对齐
      const check = spawnSync('bun', ['fmt', '--check'], {
        cwd: target,
        encoding: 'utf8',
        timeout: TIMEOUT_MS,
      });
      expect(
        check.status,
        `format-check 应通过: ${check.stdout}${check.stderr}`,
      ).toBe(0);
    },
    TIMEOUT_MS,
  );
});
