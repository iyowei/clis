/**
 * `@iyowei/wake-cli` 交互向导 (`runInitCommand`) 单元测试与伪终端取消回归:
 * 覆盖顶栏/提问样式、校验重问、同名覆盖确认与拒绝、以及 Ctrl+C / Ctrl+D EOF 平滑取消。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawn, spawnSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { parseArgs } from './args.ts';
import { type WakeInitIO, runInitCommand } from './init.ts';

const CLI_PATH = fileURLToPath(new URL('./cli.ts', import.meta.url));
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

const tempDirs: string[] = [];

function allocSandbox(arpStdout = ''): {
  root: string;
  home: string;
  binDir: string;
} {
  const root = mkdtempSync(join(tmpdir(), 'wake-init-test-'));
  tempDirs.push(root);
  const home = join(root, '.home');
  const binDir = join(root, '.bin');
  mkdirSync(join(home, 'AppData', 'Roaming'), { recursive: true });
  mkdirSync(join(home, 'AppData', 'Local'), { recursive: true });
  mkdirSync(binDir, { recursive: true });

  // 隔离宿主机实时 ARP / ip neigh 内核表, 防止 CI 虚拟机桥接网关条目注入额外向导提问导致 PTY 超时
  const arpFixture = join(binDir, 'arp-stdout.txt');
  writeFileSync(arpFixture, arpStdout, 'utf8');
  for (const binName of ['arp', 'ip']) {
    const stubPath = join(binDir, binName);
    writeFileSync(stubPath, `#!/bin/sh\ncat "${arpFixture}"\n`, {
      encoding: 'utf8',
      mode: 0o755,
    });
    chmodSync(stubPath, 0o755);
  }
  return { root, home, binDir };
}

afterEach(() => {
  while (tempDirs.length > 0) {
    rmSync(tempDirs.pop()!, { recursive: true, force: true });
  }
}, PTY_TIMEOUT_MS);

function buildIsolatedEnv(
  home: string,
  binDir?: string,
): Record<string, string> {
  const blocked = new Set([
    'WAKE_CONFIG',
    'WAKE_LANG',
    'CLIS_LANG',
    'NO_COLOR',
    'USERPROFILE',
    'APPDATA',
    'LOCALAPPDATA',
    'XDG_CONFIG_HOME',
    'HOME',
    'PATH',
  ]);
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (v === undefined || blocked.has(k.toUpperCase())) continue;
    env[k] = v;
  }
  const hostPath =
    process.env.PATH?.trim() || process.env.Path?.trim() || '/usr/bin:/bin';
  env.PATH = binDir ? `${binDir}${delimiter}${hostPath}` : hostPath;
  env.HOME = home;
  env.USERPROFILE = home;
  env.APPDATA = join(home, 'AppData', 'Roaming');
  env.LOCALAPPDATA = join(home, 'AppData', 'Local');
  env.XDG_CONFIG_HOME = join(home, '.config');
  env.NO_COLOR = '1';
  env.CLIS_TEST_OS_LOCALE = 'zh-CN';
  return env;
}

async function runPtyInit(
  execPath: string,
  args: string[],
  answers: Array<{ prompt: string; input: string }>,
  home: string,
  binDir?: string,
): Promise<{ output: string; status: number | null }> {
  const child = spawn(
    'sh',
    ['-c', 'cat | script -q /dev/null "$@"', 'sh', execPath, CLI_PATH, ...args],
    {
      cwd: home,
      env: buildIsolatedEnv(home, binDir),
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
          `wake PTY 超时 (未见 ${step.prompt}), 已收输出: ${output}`,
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

function makeStubIO(answers: Array<string | boolean | null>) {
  const queue = [...answers];
  const lines: string[] = [];
  let closed = 0;
  const io: WakeInitIO = {
    color: false,
    async ask(question, hint) {
      lines.push(hint ? `  ? ${question} [${hint}]:` : `  ? ${question}:`);
      const next = queue.shift();
      return typeof next === 'string' ? next : null;
    },
    async confirm(question, defaultYes) {
      lines.push(`  ? ${question} ${defaultYes ? '(Y/n)' : '(y/N)'}`);
      const next = queue.shift();
      return typeof next === 'boolean' ? next : null;
    },
    print(line) {
      lines.push(line);
    },
    close() {
      closed += 1;
    },
  };
  return { io, lines, closedCount: () => closed };
}

describe('wake init 交互向导单元测试', () => {
  test('提问中途取消返回退出码 0 并输出结构化警示行, 零配置落盘', async () => {
    const { root } = allocSandbox();
    const cfgPath = join(root, 'wake.json');
    const parsed = parseArgs(['init', '--config', cfgPath], 'zh');
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;

    const stub = makeStubIO([null]);
    const code = await runInitCommand({
      cli: parsed.options,
      locale: 'zh',
      color: false,
      interactive: true,
      out: (l) => stub.lines.push(l),
      err: (l) => stub.lines.push(l),
      discoverNeighbors: async () => [],
      io: stub.io,
    });

    expect(code).toBe(0);
    expect(stub.closedCount()).toBe(1);
    const text = stub.lines.join('\n');
    expect(text).toContain('▍ WAKE   配置向导');
    expect(text).toContain('  ? 目标别名 [默认: workstation]:');
    expect(text).toContain('\n\n  ! 已取消, 未保存配置');
    expect(existsSync(cfgPath)).toBe(false);
  });

  test('已有同名目标且拒绝覆盖时输出中性「配置未变更」并保持原文件不动', async () => {
    const { root } = allocSandbox();
    const cfgPath = join(root, 'wake.json');
    const original = `${JSON.stringify(
      {
        version: 1,
        defaultTarget: 'lab',
        targets: { lab: { macs: ['00:11:22:33:44:55'] } },
      },
      null,
      2,
    )}\n`;
    writeFileSync(cfgPath, original);

    const parsed = parseArgs(['init', '--config', cfgPath], 'zh');
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;

    const stub = makeStubIO(['lab', false]);
    const code = await runInitCommand({
      cli: parsed.options,
      locale: 'zh',
      color: false,
      interactive: true,
      out: (l) => stub.lines.push(l),
      err: (l) => stub.lines.push(l),
      discoverNeighbors: async () => [],
      io: stub.io,
    });

    expect(code).toBe(0);
    expect(stub.lines.join('\n')).toContain('? 目标「lab」已存在, 是否覆盖?');
    expect(stub.lines.join('\n')).toContain('  ░ 配置未变更');
    expect(readFileSync(cfgPath, 'utf8')).toBe(original);
  });

  test('非法别名与 MAC 报错内联重问而非崩溃, 修正后成功落盘', async () => {
    const { root } = allocSandbox();
    const cfgPath = join(root, 'wake.json');
    const parsed = parseArgs(['init', '--config', cfgPath], 'zh');
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;

    const stub = makeStubIO([
      'bad target!',
      'nas',
      'not-a-mac',
      'aa:bb:cc:dd:ee:ff',
      '192.0.2.20',
      '',
      true,
    ]);
    const code = await runInitCommand({
      cli: parsed.options,
      locale: 'zh',
      color: false,
      interactive: true,
      out: (l) => stub.lines.push(l),
      err: (l) => stub.lines.push(l),
      discoverNeighbors: async () => [],
      io: stub.io,
    });

    expect(code).toBe(0);
    const text = stub.lines.join('\n');
    expect(text).toContain('  ✗ ');
    expect(text).toContain('  ✓ 已保存目标 nas');
    expect(existsSync(cfgPath)).toBe(true);
  });
});

for (const { runner, execPath } of RUNNER_EXECS) {
  describe(`wake init 伪终端取消 [${runner}]`, () => {
    for (const [label, input] of [
      ['Ctrl+C', '\u0003'],
      ['Ctrl+D (EOF)', '\u0004'],
    ] as const) {
      test.skipIf(execPath === null || !ptyAvailable)(
        `按 ${label} 取消: 换行呼吸 + 警示终态、无原始异常文本且退出 0`,
        async () => {
          const { home, binDir } = allocSandbox();
          const { output, status } = await runPtyInit(
            execPath!,
            ['init'],
            [{ prompt: '[默认: workstation]:', input }],
            home,
            binDir,
          );

          expect(status).toBe(0);
          expect(output).toContain('▍ WAKE   配置向导');
          expect(output).toContain('? 目标别名 [默认: workstation]:');
          expect(output).toContain('  ! 已取消, 未保存配置');
          expect(output).not.toContain('The operation was aborted');
          // macOS BSD script(1) 在管道 EOF 瞬间可能由 PTY 驱动回显自擦除的 "^D\b\b", 剥除该零宽控制回显后再校验呼吸空行
          const visibleOutput = output
            .replaceAll('^D\b\b', '')
            .replaceAll('^C\b\b', '');
          expect(visibleOutput).toMatch(
            /\[默认: workstation\][^\r\n]*\r?\n\s*\r?\n  ! 已取消, 未保存配置/,
          );
          expect(existsSync(join(home, '.config', 'wake', 'config.json'))).toBe(
            false,
          );
        },
        PTY_TEST_TIMEOUT_MS,
      );
    }

    test.skipIf(execPath === null || !ptyAvailable)(
      '存在隔离 ARP 邻接记录时按回车跳过后再按 Ctrl+C 取消仍平滑退出 0',
      async () => {
        const { home, binDir } = allocSandbox(
          '? (192.0.2.10) at aa:bb:cc:dd:ee:ff on en0 ifscope [ethernet]\n',
        );
        const { output, status } = await runPtyInit(
          execPath!,
          ['init'],
          [
            { prompt: '[回车跳过]:', input: '\n' },
            { prompt: '[默认: workstation]:', input: '\u0003' },
          ],
          home,
          binDir,
        );

        expect(status).toBe(0);
        expect(output).toContain('192.0.2.10');
        expect(output).toContain('? 选择编号 [回车跳过]:');
        expect(output).toContain('? 目标别名 [默认: workstation]:');
        expect(output).toContain('  ! 已取消, 未保存配置');
        expect(existsSync(join(home, '.config', 'wake', 'config.json'))).toBe(
          false,
        );
      },
      PTY_TEST_TIMEOUT_MS,
    );
  });
}
