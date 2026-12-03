/**
 * create-clis 伪终端取消与提示排版端到端契约 (双运行时 bun / node):
 * 锁定 Ctrl+C / Ctrl+D EOF 换行呼吸、`▍ CREATE-CLIS ` 品牌顶栏、统一 `?` 提问与警示终态。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const CLI_PATH = fileURLToPath(new URL('./cli.ts', import.meta.url));
const TEMPLATE_DIR = fileURLToPath(
  new URL('../assets/template', import.meta.url),
);
const RUNNERS = ['bun', 'node'] as const;
const PTY_TIMEOUT_MS = 20_000;
const PTY_TEST_TIMEOUT_MS = 30_000;

const ptyAvailable =
  process.platform === 'darwin' &&
  spawnSync('script', ['-q', '/dev/null', 'true'], { timeout: 10_000 })
    .status === 0;

function resolveExec(runner: string): string | null {
  const res = spawnSync(
    runner,
    ['-e', 'process.stdout.write(process.execPath)'],
    { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], timeout: 10_000 },
  );
  if (res.status !== 0) return null;
  const trimmed = res.stdout.trim();
  return trimmed !== '' ? trimmed : null;
}

const RUNNER_EXECS = RUNNERS.map((runner) => ({
  runner,
  execPath: runner === 'bun' ? process.execPath : resolveExec(runner),
}));

const tempRoots: string[] = [];
afterEach(() => {
  while (tempRoots.length > 0) {
    rmSync(tempRoots.pop()!, { recursive: true, force: true });
  }
}, PTY_TIMEOUT_MS);

function buildEnv(home: string): Record<string, string> {
  const blocked = new Set([
    'NO_COLOR',
    'CLIS_LANG',
    'HOME',
    'USERPROFILE',
    'APPDATA',
    'LOCALAPPDATA',
    'XDG_CONFIG_HOME',
    'CREATE_CLIS_TEMPLATE_DIR',
  ]);
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (v === undefined || blocked.has(k.toUpperCase())) continue;
    env[k] = v;
  }
  env.HOME = home;
  env.USERPROFILE = home;
  env.APPDATA = join(home, 'AppData', 'Roaming');
  env.LOCALAPPDATA = join(home, 'AppData', 'Local');
  env.XDG_CONFIG_HOME = join(home, '.config');
  env.NO_COLOR = '1';
  env.CLIS_TEST_OS_LOCALE = 'zh-CN';
  env.CREATE_CLIS_TEMPLATE_DIR = TEMPLATE_DIR;
  return env;
}

async function runPtyCreate(
  execPath: string,
  args: string[],
  answers: Array<{ prompt: string; input: string }>,
  cwd: string,
  home: string,
): Promise<{ output: string; status: number | null }> {
  const child = spawn(
    'sh',
    ['-c', 'cat | script -q /dev/null "$@"', 'sh', execPath, CLI_PATH, ...args],
    {
      cwd,
      env: buildEnv(home),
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
          `create-clis PTY 超时 (未见 ${step.prompt}), 已收输出: ${output}`,
        );
      }
      await new Promise((r) => setTimeout(r, 20));
    }
    child.stdin.write(step.input);
  }
  child.stdin.end();

  const status = await Promise.race([
    new Promise<number | null>((resolve) => {
      child.on('exit', (code) => resolve(code));
    }),
    new Promise<null>((resolve) => {
      setTimeout(() => {
        child.kill('SIGKILL');
        resolve(null);
      }, PTY_TIMEOUT_MS);
    }),
  ]);
  return { output, status };
}

for (const { runner, execPath } of RUNNER_EXECS) {
  describe(`create-clis 伪终端取消 [${runner}]`, () => {
    for (const [label, input] of [
      ['Ctrl+C', '\u0003'],
      ['Ctrl+D (EOF)', '\u0004'],
    ] as const) {
      test.skipIf(execPath === null || !ptyAvailable)(
        `交互提问按 ${label} 取消: 独立换行 + 警示终态、不落目录且退 130`,
        async () => {
          const root = mkdtempSync(join(tmpdir(), 'create-clis-pty-'));
          tempRoots.push(root);
          const home = join(root, '.home');
          mkdirSync(join(home, 'AppData', 'Roaming'), { recursive: true });
          mkdirSync(join(home, 'AppData', 'Local'), { recursive: true });
          const target = join(root, 'demo-out');

          const { output, status } = await runPtyCreate(
            execPath!,
            [target, '--tier', 'core', '--no-git', '--no-install'],
            [{ prompt: '如 @me)]:', input }],
            root,
            home,
          );

          expect(status).toBe(130);
          expect(output).toContain('▍ CREATE-CLIS  新建 CLI 仓库');
          expect(output).toContain('? scope [回车跳过');
          expect(output).toContain('  ! 已取消, 未生成项目');
          // macOS BSD script(1) 在管道 EOF 瞬间可能由 PTY 驱动回显自擦除的 "^D\b\b", 剥除该零宽控制回显后再校验呼吸空行
          const visibleOutput = output
            .replaceAll('^D\b\b', '')
            .replaceAll('^C\b\b', '');
          expect(visibleOutput).toMatch(
            /如 @me\)\][^\r\n]*\r?\n\s*\r?\n  ! 已取消, 未生成项目/,
          );
          expect(existsSync(target)).toBe(false);
        },
        PTY_TEST_TIMEOUT_MS,
      );
    }
  });
}
