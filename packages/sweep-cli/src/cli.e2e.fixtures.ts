/**
 * CLI 端到端测试共享夹具: 收拢 6 个 cli.*.e2e.test.ts 的重复底座
 * (CLI 入口路径 / 双运行时探测 / runCli 环境隔离与超时 / writeConfig / 工作区生命周期管理)。
 */
import { spawn, spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type Workspace,
  type WorkspaceSpec,
  makeWorkspace,
} from '@iyowei/sweep/testing';

/** CLI 源码入口绝对路径 (双运行时 bun / node 直跑) */
export const CLI = fileURLToPath(new URL('./cli.ts', import.meta.url));

/** 双载体参数化列表 */
export const RUNNERS = ['bun', 'node'] as const;

/** 统一子进程超时 (毫秒) */
export const CLI_TIMEOUT_MS = 20_000;

/** 伪终端冒烟可用性: 经 script 分配 pty (BSD 形式, 实测仅 darwin 可靠), 探针失败即 skip */
export const ptyAvailable =
  process.platform === 'darwin' &&
  spawnSync('script', ['-q', '/dev/null', 'true'], { timeout: CLI_TIMEOUT_MS })
    .status === 0;

/** 伪终端冒烟超时 */
const PTY_TIMEOUT_MS = 20_000;
export const PTY_TEST_TIMEOUT_MS = 30_000;

const delay = (ms: number): Promise<void> =>
  new Promise((resolve) => setTimeout(resolve, ms));

/** 隔离环境变量构建: 清洗宿主机配置与被覆写键 (大小写无关), 按需收口跨平台家目录变量 */
function buildCliEnv(
  overrides: Record<string, string> = {},
  noColor = true,
): Record<string, string> {
  const blocked = new Set(['SWEEP_CONFIG', 'SWEEP_NM_CONFIG', 'NO_COLOR']);
  const overrideUpper = new Set(
    Object.keys(overrides).map((k) => k.toUpperCase()),
  );
  if (overrides.HOME !== undefined) {
    for (const k of [
      'USERPROFILE',
      'APPDATA',
      'LOCALAPPDATA',
      'XDG_CONFIG_HOME',
    ]) {
      overrideUpper.add(k);
    }
  }
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (value === undefined) continue;
    const upper = key.toUpperCase();
    if (blocked.has(upper) || overrideUpper.has(upper)) continue;
    env[key] = value;
  }
  if (overrides.HOME !== undefined) {
    // 跨平台隔离家目录: 覆盖 Windows USERPROFILE / APPDATA / LOCALAPPDATA 与 XDG_CONFIG_HOME
    env.USERPROFILE = overrides.HOME;
    env.APPDATA = join(overrides.HOME, 'AppData', 'Roaming');
    env.LOCALAPPDATA = join(overrides.HOME, 'AppData', 'Local');
    env.XDG_CONFIG_HOME = join(overrides.HOME, '.config');
  }
  Object.assign(env, overrides);
  if (noColor) {
    env.NO_COLOR = '1';
  }
  return env;
}

/** 空家目录: 平台默认配置路径因此保证 absent, 「无配置」类用例不受宿主影响 */
export function emptyHome(workspace: Workspace): string {
  const home = join(workspace.root, '.home');
  mkdirSync(join(home, 'AppData', 'Roaming'), { recursive: true });
  mkdirSync(join(home, 'AppData', 'Local'), { recursive: true });
  return home;
}

/**
 * 驱动伪终端: script 分配 pty, 见到提示再投喂下一条, stdin 全程开口, 收尾等子进程自行退出。
 * stdout / stderr 经 pty 合流, 调用方按合并文本断言。
 */
export async function runPty(
  runner: string,
  args: string[],
  answers: { prompt: string; input: string }[],
  options: { cwd: string; env: Record<string, string>; noColor?: boolean },
): Promise<{ output: string; status: number | null }> {
  const env = buildCliEnv(options.env, options.noColor !== false);

  const child = spawn(
    'sh',
    ['-c', 'cat | script -q /dev/null "$@"', 'sh', runner, CLI, ...args],
    {
      cwd: options.cwd,
      env,
      stdio: ['pipe', 'pipe', 'pipe'],
    },
  );

  let output = '';
  child.stdout.on('data', (chunk: Buffer) => {
    output += chunk.toString();
  });
  child.stderr.on('data', (chunk: Buffer) => {
    output += chunk.toString();
  });

  const deadline = Date.now() + PTY_TIMEOUT_MS;
  for (const step of answers) {
    while (!output.includes(step.prompt)) {
      if (Date.now() > deadline) {
        child.kill('SIGKILL');
        throw new Error(
          `伪终端冒烟超时 (未见提示 ${step.prompt}), 已收输出: ${output}`,
        );
      }
      await delay(20);
    }
    child.stdin.write(step.input);
  }

  child.stdin.end();

  const status = await Promise.race([
    new Promise<number | null>((resolve) => {
      child.on('exit', (code) => resolve(code));
    }),
    delay(PTY_TIMEOUT_MS).then(() => {
      child.kill('SIGKILL');
      return null;
    }),
  ]);
  return { output, status };
}

/** 探测各运行时是否可用 (统一带超时守卫, 避免探测挂死) */
export const RUNNER_AVAILABILITY: ReadonlyArray<{
  runner: (typeof RUNNERS)[number];
  available: boolean;
}> = RUNNERS.map((runner) => ({
  runner,
  available:
    spawnSync(runner, ['-v'], { timeout: CLI_TIMEOUT_MS }).status === 0,
}));

export interface RunCliOptions {
  cwd?: string;
  /** 额外环境变量 (默认注入 NO_COLOR 以稳定降级纯文本断言; 降级用例传 noColor: false) */
  env?: Record<string, string>;
  noColor?: boolean;
  timeoutMs?: number;
}

/**
 * 跑一次 CLI: 宿主变量不得泄漏进用例 (SWEEP_CONFIG / SWEEP_NM_CONFIG 一律先清, 需要时经 options.env 显式传入),
 * 缺省固定 NO_COLOR=1 稳定断言面, 统一带超时守卫。
 */
export function runCli(
  runner: string,
  args: string[],
  options: RunCliOptions = {},
) {
  const env = buildCliEnv(options.env, options.noColor !== false);
  return spawnSync(runner, [CLI, ...args], {
    encoding: 'utf8',
    cwd: options.cwd,
    env,
    timeout: options.timeoutMs ?? CLI_TIMEOUT_MS,
  });
}

/** 写 v2 配置文件 (缺省仅激活 node 预设, exclude / include 显式写空数组 = 用户接管) */
export function writeConfig(
  workspace: Workspace,
  roots: string[],
  exclude: string[] = [],
  include: string[] = [],
): string {
  const file = join(workspace.root, 'sweep-config.json');
  writeFileSync(
    file,
    JSON.stringify({
      version: 2,
      roots,
      exclude,
      include,
      presets: { node: {} },
      rules: [],
    }),
  );
  return file;
}

/**
 * 工作区生命周期管理钩子: 每份 e2e 文件独立实例化, afterEach 调用 cleanup 即可统一清理并复位数组。
 */
export function createWorkspaceTracker(): {
  make(spec: WorkspaceSpec): Promise<Workspace>;
  cleanup(): Promise<void>;
} {
  const workspaces: Workspace[] = [];
  return {
    async make(spec: WorkspaceSpec): Promise<Workspace> {
      const workspace = await makeWorkspace(spec);
      workspaces.push(workspace);
      return workspace;
    },
    async cleanup(): Promise<void> {
      try {
        await Promise.all(workspaces.map((workspace) => workspace.cleanup()));
      } finally {
        workspaces.length = 0;
      }
    },
  };
}
