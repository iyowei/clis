/**
 * 本地 CI 预演 (闸门清单的单一事实来源): 全部步骤在此一处定义, 其余消费方
 * (手动全链、lefthook pre-push、CI 多平台 job (Linux / Windows / macOS) 与 Release 前置门禁)
 * 一律经本入口调用, 不再各自枚举。
 *
 * 分组:
 * - `--verify`         验证组 (ubuntu 权威全量): build -> typecheck -> test -> smoke:install -> 只读闸门并行 (+ 可移植验收);
 * - `--verify-windows` Windows OS 兼容组: build -> 限并发 test:windows -> test:scripts -> smoke:install;
 * - `--verify-macos`   macOS OS 兼容组: build -> test -> smoke:install;
 * - `--conformance`    验收组 (语料为 macOS 口径): build -> conformance (bun + node 双 target);
 * - `--skills`         仓内工程技能组 (仅 .agents/skills/** 变更时按需触发): typecheck / test / lint / format-check;
 * - (无旗标)           全链 = 验证组 + 验收组 (重复步骤去重);
 * - `--only <step>`    单步执行 (步骤名见 `--help`);
 * - `--help`           列出步骤与分组。
 *
 * 用法: bun scripts/ci.ts [--verify | --verify-windows | --verify-macos | --conformance | --skills | --only <step> | --help]
 * 退出码: 0 全绿; 2 参数非法; 其余为首个失败步骤的退出码。
 */
import { spawn, spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import { dirname, join } from 'node:path';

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
}

/** Windows 兼容专项测试环境: 跳过已在 Linux 全量校验过的重复真机 npm pack, 禁用 npm 更新检查 */
const WINDOWS_TEST_ENV: Readonly<Record<string, string>> = {
  CI_SKIP_PACK_TEST: '1',
  NO_UPDATE_NOTIFIER: '1',
  npm_config_update_notifier: 'false',
};

const bunStep = (
  args: string[],
  opts?: Omit<Step, 'command' | 'args'>,
): Step => ({ command: 'bun', args, ...opts });
const parallelBunStep = (
  args: string[],
  opts?: Omit<Step, 'command' | 'args' | 'parallel'>,
): Step => ({ command: 'bun', args, parallel: true, ...opts });

/** 步骤表 (清单唯一来源): 键即 `--only` 接受的步骤名 */
const STEPS: Readonly<Record<string, Step>> = {
  build: bunStep(['run', 'build']),
  typecheck: bunStep(['run', 'typecheck']),
  test: bunStep(['run', 'test'], { isolatedHome: true }),
  'smoke:install': bunStep(['scripts/smoke-install.ts']),
  'test:windows': bunStep(
    [
      'x',
      '--no-install',
      'turbo',
      'run',
      'test',
      '--concurrency=2',
      '--continue=dependencies-successful',
    ],
    { isolatedHome: true, env: WINDOWS_TEST_ENV },
  ),
  'test:scripts': bunStep(['test', './scripts/'], {
    isolatedHome: true,
    env: WINDOWS_TEST_ENV,
  }),
  'typecheck:skills': bunStep(['check', '.agents/skills']),
  'test:skills': bunStep(['test', './.agents/skills/'], { isolatedHome: true }),
  'lint:skills': parallelBunStep([
    'x',
    '--no-install',
    'oxlint',
    '.agents/skills',
  ]),
  'format-check:skills': parallelBunStep(['fmt', '--check', '.agents/skills']),
  lint: parallelBunStep(['x', '--no-install', 'oxlint']),
  'format-check': parallelBunStep(['fmt', '--check']),
  'lint:refs': parallelBunStep(['scripts/lint-doc-references.ts']),
  'lint:examples': parallelBunStep(['scripts/lint-doc-examples.ts']),
  'lint:deps': parallelBunStep(['scripts/lint-dependency-direction.ts']),
  'lint:cli': parallelBunStep(['scripts/lint-cli-contracts.ts'], {
    isolatedHome: true,
  }),
  'lint:coverage': parallelBunStep([
    'scripts/transcription/validate-coverage.ts',
  ]),
  'lint:mutants': parallelBunStep([
    'scripts/transcription/make-mutants.ts',
    '--check-anchors',
  ]),
  fuzz: parallelBunStep([
    'scripts/transcription/run-diff-fuzz.ts',
    '--all-products',
  ]),
  'lint:backups': parallelBunStep(['scripts/lint-stray-backups.ts']),
  'lint:platform': parallelBunStep(['scripts/lint-cross-platform.ts']),
  'lint:lockfile': parallelBunStep(['scripts/lint-lockfile.ts']),
  // 发布凭据预检 (OIDC 换证): 发布特有, 不进任何组, 仅 Release 的 release job (获批后)
  // 经 `--only npm-trust` 调用; 非 OIDC 环境下手动跑时脚本自行跳过。
  'npm-trust': bunStep(['scripts/npm-trust-guard.ts', 'verify-oidc']),
  'conformance:portable': bunStep([
    'scripts/transcription/run-conformance.ts',
    '--all-products',
    '--runtime',
    'bun',
    '--exclude-tag',
    'apfs-block-size',
  ]),
  'conformance:bun': bunStep([
    'scripts/transcription/run-conformance.ts',
    '--all-products',
    '--runtime',
    'bun',
  ]),
  'conformance:node': bunStep([
    'scripts/transcription/run-conformance.ts',
    '--all-products',
    '--runtime',
    'node',
  ]),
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
  'lint:coverage',
  'lint:mutants',
  'fuzz',
  'lint:backups',
  'lint:platform',
  'lint:lockfile',
  'conformance:portable',
];

/** Windows OS 兼容组 (跳过 OS 无关静态检查与已在 Linux 全量校验的并发包内 npm pack; 末尾串行执行跨包管理器装包冒烟) */
const VERIFY_WINDOWS_GROUP: readonly string[] = [
  'build',
  'test:windows',
  'test:scripts',
  'smoke:install',
];

/** macOS OS 兼容组 (真实运行工作区全量单测、启动器 E2E 与跨包管理器装包冒烟) */
const VERIFY_MACOS_GROUP: readonly string[] = [
  'build',
  'test',
  'smoke:install',
];

/**
 * 验收组 (转写验收需 macOS 口径: 语料的 du 磁盘占用按 APFS 块分配录制)。
 * 组内含 build: node target 直跑 CLI 源码时按 exports 解析到 API 包 dist,
 * 而 node 不读 tsconfig paths (bun 独有), 无产物即全数 ERR_MODULE_NOT_FOUND。
 */
const CONFORMANCE_GROUP: readonly string[] = [
  'build',
  'conformance:bun',
  'conformance:node',
];

/** 仓内工程技能验证组 (仅 .agents/skills/** 变更时由 skills.yml 或本地 `bun run ci:skills` 触发) */
const SKILLS_GROUP: readonly string[] = [
  'typecheck:skills',
  'test:skills',
  'lint:skills',
  'format-check:skills',
];

const CI_HOST_TRAP_DIR = '.ci-host-trap-bin';

/** 预建隔离家目录内的标准配置子目录及宿主外部探测诱饵桩 (在 CI 隔离单测中主动模拟 VM 非空 ARP 表) */
function prepareIsolatedHome(home: string): void {
  for (const parts of [
    ['.config', 'turborepo'],
    ['.config', 'vercel'],
    ['AppData', 'Roaming'],
    ['AppData', 'Local'],
  ]) {
    fs.mkdirSync(join(home, ...parts), { recursive: true });
  }
  if (process.platform !== 'win32') {
    const trapDir = join(home, CI_HOST_TRAP_DIR);
    fs.mkdirSync(trapDir, { recursive: true });
    // 若单测未自行隔离 PATH 就调 arp/ip neigh, 主动返回虚拟网关邻居条目使其在本地 CI 预演即暴露而非漏到 GitHub Actions
    const stubs: Readonly<Record<string, string>> = {
      arp: "#!/bin/sh\nprintf '? (192.0.2.254) at 02:00:00:00:00:fe on en0 ifscope [ethernet]\\n'\n",
      ip: "#!/bin/sh\nprintf '192.0.2.254 dev eth0 lladdr 02:00:00:00:00:fe REACHABLE\\n'\n",
    };
    for (const [name, script] of Object.entries(stubs)) {
      const target = join(trapDir, name);
      fs.writeFileSync(target, script, { encoding: 'utf8', mode: 0o755 });
      fs.chmodSync(target, 0o755);
    }
  }
}

/** 在真实 HOME 下解析宿主机 node 的实际二进制目录 (避免隔离 HOME 后版本管理器 shim 丢失信任状态) */
let cachedNodeBinDir: string | null | undefined;

function resolveHostNodeBinDir(): string | null {
  if (cachedNodeBinDir !== undefined) return cachedNodeBinDir;
  const probe = spawnSync(
    'node',
    ['-e', 'process.stdout.write(process.execPath)'],
    {
      encoding: 'utf8',
      timeout: 20_000,
    },
  );
  if (probe.status === 0) {
    const execPath = (probe.stdout ?? '').trim();
    if (execPath !== '' && fs.existsSync(execPath)) {
      cachedNodeBinDir = dirname(execPath);
      return cachedNodeBinDir;
    }
  }
  cachedNodeBinDir = null;
  return null;
}

/** 将目录置顶到 PATH (按大小写无关清理旧 PATH/Path 键) */
function prependBinDirToPath(
  env: NodeJS.ProcessEnv,
  binDir: string | null,
): void {
  if (binDir === null) return;
  const sep = process.platform === 'win32' ? ';' : ':';
  const current = env.PATH ?? env.Path ?? '';
  for (const key of Object.keys(env)) {
    if (key.toUpperCase() === 'PATH') delete env[key];
  }
  env.PATH = current === '' ? binDir : `${binDir}${sep}${current}`;
}

/** 按大小写无关覆盖环境变量键 (消除 Windows 环境块重键) */
function setEnvCaseInsensitive(
  env: NodeJS.ProcessEnv,
  key: string,
  value: string,
): void {
  const upper = key.toUpperCase();
  for (const existing of Object.keys(env)) {
    if (existing.toUpperCase() === upper) delete env[existing];
  }
  env[key] = value;
}

/** 组装单步环境变量 (可选叠加隔离 HOME / XDG / AppData / Turbo 配置路径、宿主探测诱饵与步骤专有 env) */
function buildStepEnv(step: Step, home: string | undefined): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = { ...process.env, ...step.env };
  if (home !== undefined) {
    if (process.platform !== 'win32') {
      prependBinDirToPath(env, join(home, CI_HOST_TRAP_DIR));
    }
    const configDir = join(home, '.config');
    setEnvCaseInsensitive(env, 'HOME', home);
    setEnvCaseInsensitive(env, 'USERPROFILE', home);
    setEnvCaseInsensitive(env, 'XDG_CONFIG_HOME', configDir);
    setEnvCaseInsensitive(env, 'APPDATA', join(home, 'AppData', 'Roaming'));
    setEnvCaseInsensitive(env, 'LOCALAPPDATA', join(home, 'AppData', 'Local'));
    setEnvCaseInsensitive(
      env,
      'TURBO_CONFIG_DIR_PATH',
      join(configDir, 'turborepo'),
    );
    setEnvCaseInsensitive(
      env,
      'VERCEL_CONFIG_DIR_PATH',
      join(configDir, 'vercel'),
    );
  }
  prependBinDirToPath(env, resolveHostNodeBinDir());
  return env;
}

/** 跑一步串行步骤 (stdio 透传), 失败即携其退出码终止 */
function runStep(name: string): void {
  const step = STEPS[name]!;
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
      env: buildStepEnv(step, home),
    });
    if (result.error !== undefined) {
      process.stderr.write(`步骤 ${name} 启动失败: ${result.error.message}\n`);
      process.exit(1);
    }
    if (result.status !== 0) process.exit(result.status ?? 1);
  } finally {
    if (home !== undefined) {
      fs.rmSync(home, {
        recursive: true,
        force: true,
        maxRetries: 5,
        retryDelay: 100,
      });
    }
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
  const args = typeof step.args === 'function' ? step.args() : step.args;
  const home = step.isolatedHome === true ? makeTmpRoot('ci-home-') : undefined;
  if (home !== undefined) prepareIsolatedHome(home);
  let cleaned = false;
  const cleanup = (): void => {
    if (cleaned || home === undefined) return;
    cleaned = true;
    fs.rmSync(home, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 100,
    });
  };
  return new Promise((resolve) => {
    const child = spawn(step.command, args, {
      stdio: ['ignore', 'pipe', 'pipe'],
      env: buildStepEnv(step, home),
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
 * 步骤 2: 遇到连续 parallel 步骤 (lint .. lint:backups), 聚合成 batch 并发 spawnParallelStep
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
  '  --conformance      验收组 (macOS 口径): ' + CONFORMANCE_GROUP.join(' → '),
  '  --skills           仓内工程技能组 (按需): ' + SKILLS_GROUP.join(' → '),
  '  (无旗标)           全链 = 验证组 + 验收组 (去重)',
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
      arg === '--verify-macos' ||
      arg === '--conformance' ||
      arg === '--skills'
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
  if (modes[0] === '--conformance') return [...CONFORMANCE_GROUP];
  if (modes[0] === '--skills') {
    if (!fs.existsSync('.agents/skills')) {
      process.stdout.write('当前仓库无 .agents/skills 目录, 跳过技能验证组\n');
      return [];
    }
    return [...SKILLS_GROUP];
  }
  // 全链: 验证组 + 验收组中未出现过的步骤 (build 去重)
  return [
    ...VERIFY_GROUP,
    ...CONFORMANCE_GROUP.filter((name) => !VERIFY_GROUP.includes(name)),
  ];
}

if (process.argv.includes('--help')) {
  process.stdout.write(`${HELP_TEXT}\n`);
} else {
  const steps = resolveSteps(process.argv.slice(2));
  await runSteps(steps);
  process.stdout.write('\nCI 预演全绿 ✓\n');
}
