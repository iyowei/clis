/**
 * 档位裁剪单测: 两档规则面 (standard 为完整基线 / core 摘技术债登记册与依赖方向闸门)、
 * 裁剪行为 (删文件 + `scripts/ci.ts` 步骤声明手术 + 根 `package.json` 脚本摘除 + `docs/designs/README.md` 联动) 与裁剪自检。
 * 真实模板两档端到端见 `tier.e2e.test.ts`。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { join } from 'node:path';

import { makeTmpRoot } from '../../../scripts/lib/tmp-root.ts';
import { pruneTemplate, removeRulesFor } from './tier.ts';

/** 夹具 ci.ts: 形态对齐模板 `scripts/ci.ts` —— 单行条目 / 多行条目 / 组数组 / 条目自带前置注释,
 *  供步骤手术的精确断言 ("其它内容原样")。 */
const FIXTURE_CI_TS = `/**
 * 本地 CI 预演 (夹具, 形态对齐模板 scripts/ci.ts)。
 */
import { spawnSync } from 'node:child_process';

import { makeTmpRoot } from './lib/tmp-root.ts';

process.chdir(join(import.meta.dir, '..'));

const STEPS: Readonly<Record<string, Step>> = {
  build: { command: 'bun', args: ['run', 'build'] },
  'format-check': { command: 'bun', args: ['fmt', '--check'] },
  // 依赖方向闸门 (标准档; 注释随条目一并摘除)
  'lint:deps': {
    command: 'bun',
    args: ['scripts/lint-dependency-direction.ts'],
    parallel: true,
  },
  'lint:backups': { command: 'bun', args: ['scripts/lint-stray-backups.ts'] },
};

const VERIFY_GROUP: readonly string[] = [
  'build',
  'format-check',
  'lint:deps',
  'lint:backups',
];

const HELP_TEXT = [
  '  --verify           验证组: ' + VERIFY_GROUP.join(' → '),
  '步骤名: ' + Object.keys(STEPS).join(' / '),
].join('\\n');
`;

/** 夹具裁剪后的期望全文: 被摘条目 (含其前置注释) 与组数组引用行整体消失, 其余逐字节原样。 */
const FIXTURE_CI_TS_PRUNED = `/**
 * 本地 CI 预演 (夹具, 形态对齐模板 scripts/ci.ts)。
 */
import { spawnSync } from 'node:child_process';

import { makeTmpRoot } from './lib/tmp-root.ts';

process.chdir(join(import.meta.dir, '..'));

const STEPS: Readonly<Record<string, Step>> = {
  build: { command: 'bun', args: ['run', 'build'] },
  'format-check': { command: 'bun', args: ['fmt', '--check'] },
  'lint:backups': { command: 'bun', args: ['scripts/lint-stray-backups.ts'] },
};

const VERIFY_GROUP: readonly string[] = [
  'build',
  'format-check',
  'lint:backups',
];

const HELP_TEXT = [
  '  --verify           验证组: ' + VERIFY_GROUP.join(' → '),
  '步骤名: ' + Object.keys(STEPS).join(' / '),
].join('\\n');
`;

/** 夹具根 package.json: 形态对齐模板 (缩进 2 空格 + 末尾换行) */
const FIXTURE_PACKAGE_JSON = `{
  "name": "demo-monorepo",
  "scripts": {
    "build": "turbo run build",
    "lint:deps": "bun scripts/lint-dependency-direction.ts",
    "ci": "bun scripts/ci.ts"
  }
}
`;

const createdRoots: string[] = [];
afterEach(() => {
  for (const root of createdRoots.splice(0))
    rmSync(root, { recursive: true, force: true });
});

/** 建一个夹具模板根: `scripts/ci.ts` + 根 package.json + 标准档载体脚本 */
const setupCiFixture = (): string => {
  const root = makeTmpRoot('create-clis-tier-');
  createdRoots.push(root);
  mkdirSync(join(root, 'scripts'), { recursive: true });
  writeFileSync(join(root, 'scripts/ci.ts'), FIXTURE_CI_TS);
  writeFileSync(join(root, 'package.json'), FIXTURE_PACKAGE_JSON);
  writeFileSync(
    join(root, 'scripts/lint-dependency-direction.ts'),
    '// 夹具载体\n',
  );
  return root;
};

describe('removeRulesFor 档位规则面', () => {
  test('standard 档为空裁剪规则 (完整保留模板基线)', () => {
    const rule = removeRulesFor('standard');
    expect(rule.deletePaths).toEqual([]);
    expect(rule.ciSteps).toEqual([]);
    expect(rule.packageScripts).toEqual([]);
    expect(rule.workflowJobs).toEqual([]);
  });

  test('core 摘除技术债册子与依赖方向闸门, 保留核心档机制件', () => {
    const core = removeRulesFor('core');
    expect(core.deletePaths).toContain('docs/designs/tech-debt.md');
    expect(core.deletePaths).toContain('scripts/lint-dependency-direction.ts');
    expect(core.deletePaths).toContain(
      'scripts/lint-dependency-direction.test.ts',
    );
    expect(core.ciSteps).toContain('lint:deps');
    for (const kept of [
      'scripts/ci.ts',
      'scripts/lib/workspace.ts',
      'scripts/lint-stray-backups.ts',
      'docs/README.md',
    ]) {
      expect(core.deletePaths).not.toContain(kept);
    }
  });

  test('core 删除面不触及生成物骨架 (两包源码/清单与 ci.ts 摘除即打断模板)', () => {
    const core = removeRulesFor('core');
    const pkgDeletes = core.deletePaths.filter((path) =>
      path.startsWith('packages/'),
    );
    expect(pkgDeletes).toEqual([]);
    expect(core.deletePaths).not.toContain('scripts/ci.ts');
  });
});

describe('pruneTemplate 步骤声明手术', () => {
  test('指定步骤名从 STEPS 表与组数组一并消失, 其它内容原样', () => {
    const root = setupCiFixture();
    pruneTemplate(root, {
      deletePaths: ['scripts/lint-dependency-direction.ts'],
      ciSteps: ['lint:deps'],
      packageScripts: [],
    });

    const pruned = readFileSync(join(root, 'scripts/ci.ts'), 'utf8');
    expect(pruned).toBe(FIXTURE_CI_TS_PRUNED);
    expect(pruned).not.toContain('lint:deps');
    expect(existsSync(join(root, 'scripts/lint-dependency-direction.ts'))).toBe(
      false,
    );
  });

  test('裁剪自检: 路径缺失 / 步骤名缺失 / 步骤载体未进删除面 均抛错且不留半成品', () => {
    const missingPath = setupCiFixture();
    expect(() =>
      pruneTemplate(missingPath, {
        deletePaths: ['scripts/not-here/'],
        ciSteps: [],
        packageScripts: [],
      }),
    ).toThrow(/裁剪路径不存在/);

    const missingStep = setupCiFixture();
    expect(() =>
      pruneTemplate(missingStep, {
        deletePaths: [],
        ciSteps: ['lint:nonexistent'],
        packageScripts: [],
      }),
    ).toThrow(/步骤不存在/);

    // 载体未删: 摘 lint:backups 却不让它的脚本文件进删除面 —— 生成物会静默失去一道闸门
    const orphanStep = setupCiFixture();
    expect(() =>
      pruneTemplate(orphanStep, {
        deletePaths: ['scripts/lint-dependency-direction.ts'],
        ciSteps: ['lint:backups'],
        packageScripts: [],
      }),
    ).toThrow(/载体/);

    // 自检不过时不得留下半成品: ci.ts 逐字节原样, 删除面也未动
    expect(readFileSync(join(orphanStep, 'scripts/ci.ts'), 'utf8')).toBe(
      FIXTURE_CI_TS,
    );
    expect(
      existsSync(join(orphanStep, 'scripts/lint-dependency-direction.ts')),
    ).toBe(true);
  });
});

describe('pruneTemplate 脚本声明手术', () => {
  test('指定脚本名从根 package.json 消失, 其余脚本原样', () => {
    const root = setupCiFixture();
    pruneTemplate(root, {
      deletePaths: ['scripts/lint-dependency-direction.ts'],
      ciSteps: [],
      packageScripts: ['lint:deps'],
    });

    const pkg = JSON.parse(
      readFileSync(join(root, 'package.json'), 'utf8'),
    ) as {
      name: string;
      scripts: Record<string, string>;
    };
    expect('lint:deps' in pkg.scripts).toBe(false);
    expect(pkg.scripts.build).toBe('turbo run build');
    expect(pkg.scripts.ci).toBe('bun scripts/ci.ts');
    // 非 scripts 字段不受牵连
    expect(pkg.name).toBe('demo-monorepo');
  });

  test('脚本摘除自检: 脚本名缺失 / 脚本载体未进删除面 均抛错且不留半成品', () => {
    const missingScript = setupCiFixture();
    expect(() =>
      pruneTemplate(missingScript, {
        deletePaths: ['scripts/lint-dependency-direction.ts'],
        ciSteps: [],
        packageScripts: ['lint'],
      }),
    ).toThrow(/脚本不存在/);

    // 载体未删: 摘 lint:deps 却不让其脚本文件进删除面, 生成物会留下悬空脚本
    const orphanScript = setupCiFixture();
    expect(() =>
      pruneTemplate(orphanScript, {
        deletePaths: [],
        ciSteps: [],
        packageScripts: ['lint:deps'],
      }),
    ).toThrow(/脚本载体/);

    // 自检不过时不得留半成品: package.json 逐字节原样
    expect(readFileSync(join(orphanScript, 'package.json'), 'utf8')).toBe(
      FIXTURE_PACKAGE_JSON,
    );
  });
});

describe('pruneTemplate 设计文档索引 tech-debt.md 联动裁剪', () => {
  test('standard 档保留 tech-debt.md 入链; core 档删除 tech-debt.md 并替换为无死链半角 - 占位', () => {
    const setupDesigns = (readme: string): string => {
      const root = setupCiFixture();
      mkdirSync(join(root, 'docs/designs'), { recursive: true });
      writeFileSync(join(root, 'docs/designs/README.md'), readme);
      writeFileSync(join(root, 'docs/designs/tech-debt.md'), '# 技术债登记\n');
      return root;
    };
    const readme3Col =
      '# 设计文档索引\n\n| 顺序 | 文档 | 一句话 |\n| ---- | ---- | ------ |\n| 1 | [技术债登记](tech-debt.md) | 台账 |\n';

    const stdRoot = setupDesigns(readme3Col);
    pruneTemplate(stdRoot, removeRulesFor('standard'));
    expect(existsSync(join(stdRoot, 'docs/designs/tech-debt.md'))).toBe(true);
    expect(
      readFileSync(join(stdRoot, 'docs/designs/README.md'), 'utf8'),
    ).toContain('[技术债登记](tech-debt.md)');

    const coreRoot = setupDesigns(readme3Col);
    pruneTemplate(coreRoot, {
      deletePaths: [
        'docs/designs/tech-debt.md',
        'scripts/lint-dependency-direction.ts',
      ],
      ciSteps: ['lint:deps'],
      packageScripts: [],
    });
    expect(existsSync(join(coreRoot, 'docs/designs/tech-debt.md'))).toBe(false);
    const coreDesigns3 = readFileSync(
      join(coreRoot, 'docs/designs/README.md'),
      'utf8',
    );
    expect(coreDesigns3).not.toContain('tech-debt.md');
    expect(coreDesigns3).toContain('(待登记)');
    expect(coreDesigns3).not.toContain('\u2014');

    const coreRoot2Col = setupDesigns(
      '# 设计文档索引\n\n| 文档 | 一句话 |\n| ---- | ------ |\n| [技术债登记](tech-debt.md) | 台账 |\n',
    );
    pruneTemplate(coreRoot2Col, {
      deletePaths: ['docs/designs/tech-debt.md'],
      ciSteps: [],
      packageScripts: [],
    });
    const coreDesigns2 = readFileSync(
      join(coreRoot2Col, 'docs/designs/README.md'),
      'utf8',
    );
    expect(coreDesigns2).not.toContain('tech-debt.md');
    expect(coreDesigns2).toContain('| (待登记) | - |');
    expect(coreDesigns2).not.toContain('\u2014');
  });
});
