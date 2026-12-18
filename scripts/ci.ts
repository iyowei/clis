/**
 * 本地 CI 预演 (闸门清单的单一事实来源): 全部步骤在此一处定义, 其余消费方
 * (手动全链、lefthook pre-push、CI 多平台 job (Linux / Windows / macOS) 与 Release 前置门禁)
 * 一律经本入口调用, 不再各自枚举。
 *
 * 分组:
 * - `--verify`         验证组 (ubuntu 权威全量): build -> typecheck -> test -> smoke:install -> 只读闸门并行;
 * - `--verify-windows` Windows OS 兼容组: build -> 限并发 test:windows -> test:scripts -> smoke:install;
 * - `--verify-macos`   macOS OS 兼容组: build -> test -> smoke:install -> lint:c;
 * - (无旗标)           全链 = 验证组;
 * - `--only <step>`    单步执行 (步骤名见 `--help`);
 * - `--help`           列出步骤与分组。
 *
 * 用法: bun scripts/ci.ts [--verify | --verify-windows | --verify-macos | --only <step> | --help]
 * 退出码: 0 全绿; 2 参数非法; 其余为首个失败步骤的退出码。
 */
import { spawn, spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join } from 'node:path';

import {
  buildStepEnv,
  prepareIsolatedHome,
  removeIsolatedHome,
} from './lib/ci-env.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';

process.chdir(join(import.meta.dir, '..'));

/** 一个步骤: 展示名与命令参数 (args 支持惰性生成) */
interface Step {
  command: string;
  args: string[] | (() => string[]);
  /** 在隔离 HOME / USERPROFILE 下执行 (防「本地有而 CI 无」的环境态假设被本机状态掩盖) */
  isolatedHome?: boolean;
  /** 叠加给子进程的环境变量 */
  env?: Readonly<Record<string, string>>;
  /** 纯只读无副作用闸门: 连续出现时自动并行执行, 输出按声明序回放 */
  parallel?: boolean;
  /** 仅当该相对路径文件/目录存在时执行 (保障脚手架新仓快照本脚本时自动跳过仓级专属步骤) */
  whenExists?: string;
}

/** Windows 兼容专项测试环境: 跳过已在 Linux 全量校验过的重复真机 npm pack, 禁用 npm 更新检查 */
const WINDOWS_TEST_ENV: Readonly<Record<string, string>> = {
  CI_SKIP_PACK_TEST: '1',
  NO_UPDATE_NOTIFIER: '1',
  npm_config_update_notifier: 'false',
};

/** 步骤表 (清单唯一来源): 键即 `--only` 接受的步骤名 (须维持标准对象字面量形态以供模板按档裁剪精确摘除) */
const STEPS: Readonly<Record<string, Step>> = {
  build: { command: 'bun', args: ['run', 'build'] },
  typecheck: { command: 'bun', args: ['run', 'typecheck'] },
  test: { command: 'bun', args: ['run', 'test'], isolatedHome: true },
  'smoke:install': { command: 'bun', args: ['scripts/smoke-install.ts'] },
  'test:windows': {
    command: 'bun',
    args: [
      'x',
      '--no-install',
      'turbo',
      'run',
      'test',
      '--concurrency=2',
      '--continue=dependencies-successful',
    ],
    isolatedHome: true,
    env: WINDOWS_TEST_ENV,
  },
  'test:scripts': {
    command: 'bun',
    args: ['test', './scripts/'],
    isolatedHome: true,
    env: WINDOWS_TEST_ENV,
  },
  lint: {
    command: 'bun',
    args: ['x', '--no-install', 'oxlint'],
    parallel: true,
  },
  'format-check': { command: 'bun', args: ['fmt', '--check'], parallel: true },
  'lint:refs': {
    command: 'bun',
    args: ['scripts/lint-doc-references.ts'],
    parallel: true,
  },
  'lint:examples': {
    command: 'bun',
    args: ['scripts/lint-doc-examples.ts'],
    parallel: true,
  },
  'lint:deps': {
    command: 'bun',
    args: ['scripts/lint-dependency-direction.ts'],
    parallel: true,
  },
  'lint:cli': {
    command: 'bun',
    args: ['scripts/lint-cli-contracts.ts'],
    isolatedHome: true,
    parallel: true,
  },
  'lint:tools': {
    command: 'bun',
    args: ['scripts/sync-tools.ts', '--check'],
    parallel: true,
    whenExists: 'tools.manifest.json',
  },
  'lint:c': {
    command: 'bun',
    args: ['scripts/lint-native-c.ts', '--check'],
    parallel: true,
    whenExists: 'scripts/lint-native-c.ts',
  },
  'lint:rust': {
    command: 'bun',
    args: ['scripts/lint-rust.ts', '--check'],
    whenExists: 'scripts/lint-rust.ts',
  },
  'lint:backups': {
    command: 'bun',
    args: ['scripts/lint-stray-backups.ts'],
    parallel: true,
  },
  'lint:platform': {
    command: 'bun',
    args: ['scripts/lint-cross-platform.ts'],
    parallel: true,
  },
  'lint:lockfile': {
    command: 'bun',
    args: ['scripts/lint-lockfile.ts'],
    parallel: true,
  },
  // 发布凭据预检 (OIDC 换证): 发布特有, 不进任何组, 仅 Release 的 release job (获批后)
  // 经 `--only npm-trust` 调用; 非 OIDC 环境下手动跑时脚本自行跳过。
  'npm-trust': {
    command: 'bun',
    args: ['scripts/npm-trust-guard.ts', 'verify-oidc'],
  },
};

/** 验证组 (ubuntu 权威全量; CI 的 verify job 即此组) */
const VERIFY_GROUP: readonly string[] = [
  'build',
  'typecheck',
  'test',
  'smoke:install',
  'lint',
  'format-check',
  'lint:refs',
  'lint:examples',
  'lint:deps',
  'lint:cli',
  'lint:tools',
  'lint:c',
  'lint:backups',
  'lint:platform',
  'lint:lockfile',
  'lint:rust',
];

/** Windows OS 兼容组 (跳过 OS 无关静态检查与已在 Linux 全量校验的并发包内 npm pack; 末尾串行执行跨包管理器装包冒烟) */
const VERIFY_WINDOWS_GROUP: readonly string[] = [
  'build',
  'test:windows',
  'test:scripts',
  'smoke:install',
  'lint:rust',
];

/** macOS OS 兼容组 (真实运行工作区全量单测、启动器 E2E 与跨包管理器装包冒烟) */
const VERIFY_MACOS_GROUP: readonly string[] = [
  'build',
  'test',
  'smoke:install',
  'lint:c',
  'lint:rust',
];

/** 跑一步串行步骤 (stdio 透传), 失败即携其退出码终止 */
function runStep(name: string): void {
  const step = STEPS[name]!;
  if (step.whenExists !== undefined && !existsSync(step.whenExists)) {
    return;
  }
  process.stdout.write(`\n=== ${name} ===\n`);
  const args = typeof step.args === 'function' ? step.args() : step.args;
  const home = step.isolatedHome === true ? makeTmpRoot('ci-home-') : undefined;
  try {
    if (home !== undefined) {
      prepareIsolatedHome(home);
      process.stdout.write(`隔离 HOME: ${home}\n`);
    }
    const result = spawnSync(step.command, args, {
      stdio: 'inherit',
      env: buildStepEnv(step.env, home),
    });
    if (result.error !== undefined) {
      process.stderr.write(`步骤 ${name} 启动失败: ${result.error.message}\n`);
      process.exit(1);
    }
    if (result.status !== 0) process.exit(result.status ?? 1);
  } finally {
    if (home !== undefined) removeIsolatedHome(home);
  }
}

interface ParallelResult {
  name: string;
  status: number;
  stdout: string;
  stderr: string;
}

/** 异步执行单条只读并行步骤并收集输出 (同步兑现 isolatedHome 并在结束时清理) */
function spawnParallelStep(name: string): Promise<ParallelResult> {
  const step = STEPS[name]!;
  if (step.whenExists !== undefined && !existsSync(step.whenExists)) {
    return Promise.resolve({ name, status: 0, stdout: '', stderr: '' });
  }
  const args = typeof step.args === 'function' ? step.args() : step.args;
  const home = step.isolatedHome === true ? makeTmpRoot('ci-home-') : undefined;
  if (home !== undefined) prepareIsolatedHome(home);
  let cleaned = false;
  const cleanup = (): void => {
    if (cleaned || home === undefined) return;
    cleaned = true;
    removeIsolatedHome(home);
  };
  return new Promise((resolve) => {
    const child = spawn(step.command, args, {
      stdio: ['ignore', 'pipe', 'pipe'],
      env: buildStepEnv(step.env, home),
    });
    let stdout = '';
    let stderr = '';
    child.stdout.setEncoding('utf8');
    child.stderr.setEncoding('utf8');
    child.stdout.on('data', (chunk: string) => {
      stdout += chunk;
    });
    child.stderr.on('data', (chunk: string) => {
      stderr += chunk;
    });
    child.on('error', (error) => {
      cleanup();
      resolve({
        name,
        status: 1,
        stdout,
        stderr: `${stderr}步骤 ${name} 启动失败: ${error.message}\n`,
      });
    });
    child.on('close', (code) => {
      cleanup();
      resolve({ name, status: code ?? 1, stdout, stderr });
    });
  });
}

/** 并行执行连续的只读检查步骤, 按原声明顺序整块回放输出并在首个失败处退出 */
async function runParallelBatch(names: readonly string[]): Promise<void> {
  const results = await Promise.all(names.map(spawnParallelStep));
  let firstFailure = 0;
  for (const res of results) {
    process.stdout.write(`\n=== ${res.name} ===\n`);
    if (res.stdout.length > 0) process.stdout.write(res.stdout);
    if (res.stderr.length > 0) process.stderr.write(res.stderr);
    if (res.status !== 0 && firstFailure === 0) firstFailure = res.status;
  }
  if (firstFailure !== 0) process.exit(firstFailure);
}

/**
 * 按步骤序列编排执行: 连续的 parallel 步骤自动成批并发, 其余严格串行。
 *
 * ### 数据流转示例
 * ```text
 * Input:  names = ['build', 'typecheck', 'test', 'lint', 'format-check', 'lint:refs', ...]
 * 步骤 1: 逐项扫描, 非 parallel 步骤直接串行 runStep (其中 test 挂载临时隔离 HOME)
 * 步骤 2: 遇到连续 parallel 步骤 (lint .. lint:lockfile), 聚合成 batch 并发 spawnParallelStep
 * 步骤 3: 按原声明顺序整块回放各步 stdout/stderr, 首个非零退出码终止进程
 * Output: 全绿返回 void; 任一步失败以该步退出码退出
 * ```
 */
async function runSteps(names: readonly string[]): Promise<void> {
  let index = 0;
  while (index < names.length) {
    const name = names[index]!;
    if (STEPS[name]?.parallel === true) {
      const batch: string[] = [];
      while (index < names.length && STEPS[names[index]!]?.parallel === true) {
        batch.push(names[index]!);
        index += 1;
      }
      if (batch.length === 1) runStep(batch[0]!);
      else await runParallelBatch(batch);
      continue;
    }
    runStep(name);
    index += 1;
  }
}

/** 帮助文本 */
const HELP_TEXT = [
  '本地 CI 预演 (闸门清单单一事实来源)',
  '',
  '用法: bun scripts/ci.ts [选项]',
  '  --verify           验证组 (Linux 全量): ' + VERIFY_GROUP.join(' → '),
  '  --verify-windows   Windows 兼容组: ' + VERIFY_WINDOWS_GROUP.join(' → '),
  '  --verify-macos     macOS 兼容组: ' + VERIFY_MACOS_GROUP.join(' → '),
  '  (无旗标)           全链 = 验证组',
  '  --only <step>      单步执行',
  '  --help             本帮助',
  '',
  '步骤名: ' + Object.keys(STEPS).join(' / '),
].join('\n');

/** 解析入口旗标为待跑步骤序列 (显式拒绝未知旗标与互斥组合) */
function resolveSteps(argv: string[]): string[] {
  const modes: string[] = [];
  let onlyStep: string | undefined;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i]!;
    if (
      arg === '--verify' ||
      arg === '--verify-windows' ||
      arg === '--verify-macos'
    ) {
      modes.push(arg);
      continue;
    }
    if (arg === '--only') {
      const name = argv[i + 1];
      if (name === undefined || STEPS[name] === undefined) {
        process.stderr.write(
          `--only 缺步骤名或步骤不存在: ${String(name)}\n\n${HELP_TEXT}\n`,
        );
        process.exit(2);
      }
      onlyStep = name;
      modes.push('--only');
      i += 1;
      continue;
    }
    process.stderr.write(`未知参数: ${arg}\n\n${HELP_TEXT}\n`);
    process.exit(2);
  }

  if (modes.length > 1) {
    process.stderr.write(
      `旗标互斥, 一次只能指定一种模式: ${modes.join(', ')}\n\n${HELP_TEXT}\n`,
    );
    process.exit(2);
  }
  if (onlyStep !== undefined) return [onlyStep];
  if (modes[0] === '--verify') return [...VERIFY_GROUP];
  if (modes[0] === '--verify-windows') return [...VERIFY_WINDOWS_GROUP];
  if (modes[0] === '--verify-macos') return [...VERIFY_MACOS_GROUP];
  return [...VERIFY_GROUP];
}

if (process.argv.includes('--help')) {
  process.stdout.write(`${HELP_TEXT}\n`);
} else {
  const steps = resolveSteps(process.argv.slice(2));
  await runSteps(steps);
  process.stdout.write('\nCI 预演全绿 ✓\n');
}
