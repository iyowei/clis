import { afterAll, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { CLI_COMMAND_SPECS } from './cli-contract.ts';

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));
const SKILL_DIR = dirname(SCRIPT_DIR);
const CLI_PATH = join(SCRIPT_DIR, 'harden.ts');
const SCHEMA_PATH = join(SKILL_DIR, 'schemas', 'output-contract.schema.json');

const created: string[] = [];

function makeIsolatedGitRepo(): {
  repo: string;
  home: string;
  tmpBase: string;
  target: string;
  env: Record<string, string>;
} {
  const root = mkdtempSync(join(tmpdir(), 'hl-eval-'));
  created.push(root);
  const repo = join(root, 'repo');
  const home = join(root, 'home');
  const tmpBase = join(root, 'tmp-base');
  const target = 'pkg/calc';
  mkdirSync(join(repo, target, 'src'), { recursive: true });
  mkdirSync(home, { recursive: true });
  mkdirSync(tmpBase, { recursive: true });

  writeFileSync(
    join(repo, 'package.json'),
    `${JSON.stringify({ name: 'demo-repo', private: true }, null, 2)}\n`,
  );
  writeFileSync(join(repo, 'AGENTS.md'), '# baseline agents\n');
  writeFileSync(
    join(repo, target, 'src/divide.ts'),
    [
      'export function safeDivide(a: number, b: number): number {',
      '  return a / b;',
      '}',
    ].join('\n'),
  );
  writeFileSync(
    join(repo, target, 'src/divide.test.ts'),
    [
      "import { expect, test } from 'bun:test';",
      "import { safeDivide } from './divide.ts';",
      "test('basic', () => { expect(safeDivide(6, 2)).toBe(3); });",
    ].join('\n'),
  );

  const env: Record<string, string> = {
    ...(process.env as Record<string, string>),
    HOME: home,
    USERPROFILE: home,
    XDG_CONFIG_HOME: join(home, '.config'),
    APPDATA: join(home, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(home, 'AppData', 'Local'),
    HARDEN_LOOP_TMP_BASE: tmpBase,
  };
  const runGit = (args: string[]) => {
    const res = spawnSync('git', args, {
      cwd: repo,
      encoding: 'utf8',
      env,
      timeout: 15_000,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    if (res.status !== 0) {
      throw new Error(`git ${args.join(' ')} failed: ${res.stderr}`);
    }
  };
  runGit(['init']);
  runGit(['config', 'user.email', 'test@example.com']);
  runGit(['config', 'user.name', 'Test User']);
  runGit(['add', '.']);
  runGit(['commit', '-m', 'chore: init']);
  // 模拟启动前已有外部脏文件 AGENTS.md (全程不得被误暂存或误报越界)
  writeFileSync(join(repo, 'AGENTS.md'), '# baseline agents\n# dirty\n');

  return { repo, home, tmpBase, target, env };
}

function runCli(
  args: string[],
  env: Record<string, string>,
): { status: number | null; stdout: string; stderr: string } {
  const res = spawnSync('bun', [CLI_PATH, ...args], {
    encoding: 'utf8',
    env,
    timeout: 30_000,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  return {
    status: res.status,
    stdout: res.stdout ?? '',
    stderr: res.stderr ?? res.error?.message ?? '',
  };
}

interface JsonSchemaNode {
  $ref?: string;
  oneOf?: JsonSchemaNode[];
  type?: string | string[];
  const?: unknown;
  enum?: unknown[];
  required?: string[];
  properties?: Record<string, JsonSchemaNode>;
  items?: JsonSchemaNode;
  additionalProperties?: boolean;
  minimum?: number;
  minLength?: number;
}

function jsonTypeOf(value: unknown): string {
  if (value === null) return 'null';
  if (Array.isArray(value)) return 'array';
  if (typeof value === 'number' && Number.isInteger(value)) return 'integer';
  return typeof value;
}

function validateSchema(
  value: unknown,
  node: JsonSchemaNode,
  defs: Record<string, JsonSchemaNode>,
  path = '$',
): string[] {
  if (node.$ref !== undefined) {
    const key = node.$ref.replace('#/$defs/', '');
    const target = defs[key];
    if (target === undefined) return [`${path}: unknown ref ${node.$ref}`];
    return validateSchema(value, target, defs, path);
  }
  if (node.oneOf !== undefined) {
    const matched = node.oneOf.filter(
      (branch) => validateSchema(value, branch, defs, path).length === 0,
    );
    return matched.length === 1
      ? []
      : [`${path}: expected exactly 1 oneOf match, got ${matched.length}`];
  }
  if (node.const !== undefined && value !== node.const) {
    return [`${path}: expected const ${String(node.const)}`];
  }
  if (node.enum !== undefined && !node.enum.includes(value)) {
    return [`${path}: value not in enum`];
  }
  if (node.type !== undefined) {
    const types = Array.isArray(node.type) ? node.type : [node.type];
    const actual = jsonTypeOf(value);
    const ok = types.some(
      (t) => t === actual || (t === 'number' && actual === 'integer'),
    );
    if (!ok) return [`${path}: expected ${types.join('|')}, got ${actual}`];
  }
  if (typeof value === 'object' && value !== null && !Array.isArray(value)) {
    const obj = value as Record<string, unknown>;
    const errs: string[] = [];
    for (const req of node.required ?? []) {
      if (!(req in obj)) errs.push(`${path}: missing required "${req}"`);
    }
    if (node.additionalProperties === false && node.properties !== undefined) {
      for (const k of Object.keys(obj)) {
        if (!(k in node.properties)) errs.push(`${path}: extra key "${k}"`);
      }
    }
    for (const [k, propSchema] of Object.entries(node.properties ?? {})) {
      if (k in obj) {
        errs.push(...validateSchema(obj[k], propSchema, defs, `${path}.${k}`));
      }
    }
    return errs;
  }
  if (Array.isArray(value) && node.items !== undefined) {
    const errs: string[] = [];
    for (let i = 0; i < value.length; i += 1) {
      errs.push(...validateSchema(value[i], node.items, defs, `${path}[${i}]`));
    }
    return errs;
  }
  return [];
}

afterAll(() => {
  for (const d of created) rmSync(d, { recursive: true, force: true });
}, 30_000);

describe('harden-loop evaluate 先红后绿、越界拦截、回滚与原子提交 E2E', () => {
  test('拦截假回归测试 (先红后绿失败 + 第 2 次自动回滚), 真实修复通过先红后绿且原子提交不碰 AGENTS.md', () => {
    const { repo, target, env } = makeIsolatedGitRepo();
    const schema = JSON.parse(readFileSync(SCHEMA_PATH, 'utf8')) as {
      $defs: Record<string, JsonSchemaNode>;
    } & JsonSchemaNode;
    const assertMatchesSchema = (jsonText: string) => {
      const parsed = JSON.parse(jsonText) as unknown;
      expect(validateSchema(parsed, schema, schema.$defs)).toEqual([]);
      return parsed as Record<string, unknown>;
    };

    const st = runCli(['status', '--repo', repo, '--target', target], env);
    expect(st.status).toBe(0);
    assertMatchesSchema(st.stdout);

    const sc = runCli(
      [
        'scan',
        '--repo',
        repo,
        '--target',
        target,
        '--no-coverage',
        '--no-cli-fuzz',
      ],
      env,
    );
    expect(sc.status).toBe(0);
    assertMatchesSchema(sc.stdout);

    // 1. 先测虚假回归测试被先红后绿物理拦截, 第 2 次失败自动无损回滚
    const b1 = runCli(
      [
        'begin-round',
        '--repo',
        repo,
        '--target',
        target,
        '--no-coverage',
        '--no-cli-fuzz',
      ],
      env,
    );
    expect(b1.status).toBe(0);
    const r1 = assertMatchesSchema(b1.stdout) as { roundId: string };

    writeFileSync(
      join(repo, target, 'src/divide.ts'),
      'export function safeDivide(a: number, b: number): number {\n  if (b === 0) throw new Error("div by zero");\n  return a / b;\n}\n',
    );
    // 假测试: 根本没测 b === 0, 在旧代码上也会通过!
    writeFileSync(
      join(repo, target, 'src/fake.test.ts'),
      "import { expect, test } from 'bun:test';\ntest('fake', () => { expect(1 + 1).toBe(2); });\n",
    );

    const evFail1 = runCli(
      [
        'evaluate',
        '--repo',
        repo,
        '--target',
        target,
        '--round',
        r1.roundId,
        '--summary',
        'guard zero',
        '--no-commit',
      ],
      env,
    );
    expect(evFail1.status).toBe(1);
    const fail1Obj = assertMatchesSchema(evFail1.stdout) as {
      verdict: string;
      reason: string;
    };
    expect(fail1Obj.verdict).toBe('FIX_NEEDED');
    expect(fail1Obj.reason).toContain('先红后绿验真失败');

    // 第 2 次仍未修正 -> 自动按基线快照无损回滚并清理新建 fake.test.ts
    const evFail2 = runCli(
      [
        'evaluate',
        '--repo',
        repo,
        '--target',
        target,
        '--round',
        r1.roundId,
        '--summary',
        'guard zero retry',
        '--no-commit',
      ],
      env,
    );
    expect(evFail2.status).toBe(1);
    const fail2Obj = assertMatchesSchema(evFail2.stdout) as {
      verdict: string;
    };
    expect(fail2Obj.verdict).toBe('ROLLED_BACK');
    expect(existsSync(join(repo, target, 'src/fake.test.ts'))).toBe(false);
    expect(
      readFileSync(join(repo, target, 'src/divide.ts'), 'utf8'),
    ).not.toContain('div by zero');

    // 2. 真实修复 + 真正覆盖缺陷的回归测试 -> 先红后绿通过 + 原子提交不碰 AGENTS.md
    const b2 = runCli(
      [
        'begin-round',
        '--repo',
        repo,
        '--target',
        target,
        '--no-coverage',
        '--no-cli-fuzz',
      ],
      env,
    );
    const r2 = assertMatchesSchema(b2.stdout) as { roundId: string };

    // 先测试越界改动检测 (新建仓外文件 -> SCOPE_VIOLATION)
    const strayFile = join(repo, 'stray-outside.txt');
    writeFileSync(strayFile, 'oops\n');
    writeFileSync(
      join(repo, target, 'src/divide.ts'),
      'export function safeDivide(a: number, b: number): number {\n  if (b === 0) throw new Error("div by zero");\n  return a / b;\n}\n',
    );
    const evScope = runCli(
      [
        'evaluate',
        '--repo',
        repo,
        '--target',
        target,
        '--round',
        r2.roundId,
        '--summary',
        'scope test',
      ],
      env,
    );
    expect(evScope.status).toBe(1);
    expect(assertMatchesSchema(evScope.stdout).verdict).toBe('SCOPE_VIOLATION');
    rmSync(strayFile, { force: true });

    // 补齐真实回归测试后 evaluate 通过并自动本地原子提交
    writeFileSync(
      join(repo, target, 'src/divide.test.ts'),
      [
        "import { expect, test } from 'bun:test';",
        "import { safeDivide } from './divide.ts';",
        "test('basic', () => { expect(safeDivide(6, 2)).toBe(3); });",
        "test('zero throws', () => { expect(() => safeDivide(6, 0)).toThrow(/div by zero/); });",
      ].join('\n'),
    );
    const evOk = runCli(
      [
        'evaluate',
        '--repo',
        repo,
        '--target',
        target,
        '--round',
        r2.roundId,
        '--summary',
        'guard divide by zero',
      ],
      env,
    );
    expect(evOk.status).toBe(0);
    const okObj = assertMatchesSchema(evOk.stdout) as {
      verdict: string;
      commitHash: string | null;
      redBeforeGreen: { redConfirmed: boolean };
    };
    expect(okObj.verdict).toBe('KEEP');
    expect(okObj.redBeforeGreen.redConfirmed).toBe(true);
    expect(typeof okObj.commitHash).toBe('string');

    // 确认 AGENTS.md 仍保持未暂存脏状态, 未被误提交
    const gitSt = spawnSync('git', ['status', '--short'], {
      cwd: repo,
      encoding: 'utf8',
      env,
      timeout: 10_000,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    expect(gitSt.stdout.trim()).toBe('M AGENTS.md');

    // 3. 验证 report & recover 输出符合 Schema
    const rep = runCli(['report', '--repo', repo, '--target', target], env);
    expect(rep.status).toBe(0);
    assertMatchesSchema(rep.stdout);

    const b3 = runCli(
      [
        'begin-round',
        '--repo',
        repo,
        '--target',
        target,
        '--no-coverage',
        '--no-cli-fuzz',
      ],
      env,
    );
    const r3 = assertMatchesSchema(b3.stdout) as { roundId: string };
    writeFileSync(join(repo, target, 'src/temp.ts'), 'export const t = 1;\n');
    const rec = runCli(
      ['recover', '--repo', repo, '--target', target, '--round', r3.roundId],
      env,
    );
    expect(rec.status).toBe(0);
    assertMatchesSchema(rec.stdout);
    expect(existsSync(join(repo, target, 'src/temp.ts'))).toBe(false);
  }, 30_000);
});

describe('harden-loop CLI 契约与文档双向同源检验', () => {
  test('--help / -h / help 与参数错误退出码 2; 文档与 CLI_COMMAND_SPECS 双向 100% 覆盖', () => {
    const root = mkdtempSync(join(tmpdir(), 'hl-cli-'));
    created.push(root);
    const env: Record<string, string> = {
      ...(process.env as Record<string, string>),
      HOME: root,
      USERPROFILE: root,
    };
    expect(runCli(['--help'], env).status).toBe(0);
    expect(runCli(['-h'], env).status).toBe(0);
    expect(runCli(['help', 'evaluate'], env).status).toBe(0);
    expect(runCli(['evaluate', '--help'], env).status).toBe(0);
    expect(runCli(['unknown-subcmd'], env).status).toBe(2);
    expect(runCli(['status', '--target', '   '], env).status).toBe(2);
    expect(runCli(['status', '--target', 'a', '--bogus'], env).status).toBe(2);

    const docsText = [
      readFileSync(join(SKILL_DIR, 'SKILL.md'), 'utf8'),
      readFileSync(
        join(SKILL_DIR, 'references/workflow-and-contracts.md'),
        'utf8',
      ),
      readFileSync(join(SKILL_DIR, 'references/dual-angle-rubric.md'), 'utf8'),
    ].join('\n');

    const registered = Object.keys(CLI_COMMAND_SPECS);
    for (const cmd of registered) {
      expect(
        new RegExp(`\\b${cmd.replaceAll('-', '\\-')}\\b`).test(docsText),
      ).toBe(true);
    }
    for (const m of docsText.matchAll(/harden\.ts\s+([a-z][a-z0-9-]*)\b/g)) {
      const sub = m[1]!;
      expect(sub === 'help' || sub in CLI_COMMAND_SPECS).toBe(true);
    }
  }, 30_000);
});
