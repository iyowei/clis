import { afterEach, beforeEach, describe, expect, it } from 'bun:test';

import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { runCli } from './cli.ts';

function writeTree(root: string, files: Record<string, string>): void {
  for (const [rel, content] of Object.entries(files)) {
    const abs = join(root, rel);
    mkdirSync(join(abs, '..'), { recursive: true });
    writeFileSync(abs, content, 'utf8');
  }
}

describe('@iyowei/rig-cli', () => {
  let tmpRoot = '';

  beforeEach(() => {
    tmpRoot = mkdtempSync(join(tmpdir(), 'rig-cli-test-'));
  });

  afterEach(() => {
    if (tmpRoot) rmSync(tmpRoot, { recursive: true, force: true });
  });

  it('emits valid External Verifier JSON Protocol v1 envelope on pass and GATE_FAILED', async () => {
    writeTree(tmpRoot, {
      'package.json': '{"name":"cli-demo"}',
      'bun.lock': '{}\n',
      '.gitignore': '.env*\n',
      '.containerignore': '.git\n.env*\n',
      Containerfile: [
        'FROM docker.io/oven/bun:1.4.5-alpine',
        'ARG APP_RELEASE=""',
        'COPY --chown=bun:bun src ./src',
        'ENV LOG_FORMAT=json LOG_TO_FILE=false',
        'USER bun',
        'CMD ["bun", "./src/index.ts"]',
      ].join('\n'),
      'src/index.ts': 'process.once("SIGTERM", () => {});\n',
    });

    const outLines: string[] = [];
    const errLines: string[] = [];
    const code = await runCli(
      [
        tmpRoot,
        '--only',
        'container,twelve-factor',
        '--strict',
        '--json',
        '--lang',
        'en',
      ],
      {
        out: (l) => outLines.push(l),
        err: (l) => errLines.push(l),
        colorChannels: () => ({ stdout: false, stderr: false }),
      },
    );
    expect(code).toBe(0);
    expect(errLines).toHaveLength(0);
    const parsed = JSON.parse(outLines.join('\n')) as {
      ok: boolean;
      report: {
        passed: boolean;
        probes: unknown[];
        verdict: { executedCount: number };
      };
    };
    expect(parsed.ok).toBe(true);
    expect(parsed.report.passed).toBe(true);
    expect(parsed.report.verdict.executedCount).toBeGreaterThan(0);

    // 破坏 Containerfile 触发 GATE_FAILED
    writeFileSync(
      join(tmpRoot, 'Containerfile'),
      'FROM oven/bun:latest\nCMD bun run x\n',
    );
    const failOut: string[] = [];
    const failCode = await runCli(
      [tmpRoot, '--only', 'container', '--strict', '--json', '--lang', 'en'],
      {
        out: (l) => failOut.push(l),
        err: () => {},
        colorChannels: () => ({ stdout: false, stderr: false }),
      },
    );
    expect(failCode).toBe(1);
    const failParsed = JSON.parse(failOut.join('\n')) as {
      ok: boolean;
      code: string;
      report: { passed: boolean };
    };
    expect(failParsed.ok).toBe(false);
    expect(failParsed.code).toBe('GATE_FAILED');
    expect(failParsed.report.passed).toBe(false);
  });

  it('supports doctor, rules, init, baseline, help, version, and rejects --locale', async () => {
    const run = async (args: string[]) => {
      const out: string[] = [];
      const err: string[] = [];
      const code = await runCli(args, {
        cwd: tmpRoot,
        baselineCacheDir: join(tmpRoot, '.cache'),
        out: (l) => out.push(l),
        err: (l) => err.push(l),
        colorChannels: () => ({ stdout: false, stderr: false }),
      });
      return { code, out: out.join('\n'), err: err.join('\n') };
    };

    const ver = await run(['--version', '--json']);
    expect(ver.code).toBe(0);
    expect((JSON.parse(ver.out) as { ok: boolean }).ok).toBe(true);

    const helpEn = await run(['--help', '--lang', 'en']);
    expect(helpEn.code).toBe(0);
    expect(helpEn.out).toContain('--json');
    expect(/[\u4e00-\u9fff]/.test(helpEn.out)).toBe(false);

    const doc = await run(['doctor', '--json', '--lang', 'en']);
    expect(doc.code).toBe(0);
    expect((JSON.parse(doc.out) as { ok: boolean }).ok).toBe(true);

    const rulesRes = await run(['rules', '--probe', 'container', '--json']);
    expect(rulesRes.code).toBe(0);
    const rulesObj = JSON.parse(rulesRes.out) as {
      ok: boolean;
      rules: unknown[];
    };
    expect(rulesObj.ok).toBe(true);
    expect(rulesObj.rules.length).toBeGreaterThan(0);

    const initRes = await run(['init', '--json']);
    expect(initRes.code).toBe(0);
    const initDup = await run(['init', '--json']);
    expect(initDup.code).toBe(1);
    expect(
      (JSON.parse(initDup.err) as { error: { code: string } }).error.code,
    ).toBe('CONFIG_EXISTS');

    const baseRes = await run(['baseline', '--json']);
    expect(baseRes.code).toBe(0);

    const badLocale = await run(['--locale', 'en', '--json']);
    expect(badLocale.code).toBe(1);
    expect(
      (JSON.parse(badLocale.err) as { error: { code: string } }).error.code,
    ).toBe('INVALID_ARGUMENT');
  });

  it('init refuses to write through a .rig.json symlink even with --force', async () => {
    const victim = join(tmpRoot, 'victim.txt');
    writeFileSync(victim, 'ORIGINAL', 'utf8');
    const link = join(tmpRoot, '.rig.json');
    try {
      symlinkSync(victim, link);
    } catch {
      // Windows 无符号链接权限时跳过
      return;
    }
    const out: string[] = [];
    const err: string[] = [];
    const code = await runCli(['init', '--force', '--json', '--lang', 'en'], {
      cwd: tmpRoot,
      out: (l) => out.push(l),
      err: (l) => err.push(l),
      colorChannels: () => ({ stdout: false, stderr: false }),
    });
    expect(code).toBe(1);
    expect(
      (JSON.parse(err.join('\n')) as { error: { code: string } }).error.code,
    ).toBe('UNSAFE_CONFIG_PATH');
    expect(readFileSync(victim, 'utf8')).toBe('ORIGINAL');
  });
});
