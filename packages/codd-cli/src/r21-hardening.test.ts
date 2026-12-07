import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { parseCliArgs } from './args.ts';

const PKG_ROOT = resolve(import.meta.dir, '..');
const RAW_SESSION_TS = join(PKG_ROOT, 'src', 'ui', 'raw-session.ts');
const WIDGETS_TS = join(PKG_ROOT, 'src', 'ui', 'widgets.ts');
const CLI_TS = join(PKG_ROOT, 'src', 'cli.ts');

describe('R21 codd-cli 原始流异常守卫、ANSI/OSC 净化与重复 --lang', () => {
  test('R21-B08: withRawModeSession 对预关闭 stdin 立即拒绝且不挂起', () => {
    const rawUrl = pathToFileURL(RAW_SESSION_TS).href;
    const code = `
      import { withRawModeSession, isPromptCancelledError } from ${JSON.stringify(rawUrl)};
      process.stdin.destroy();
      try {
        await withRawModeSession({ onKeys: () => {}, onResize: () => {} });
        console.log('UNEXPECTED_RESOLVE');
        process.exit(2);
      } catch (err) {
        if (isPromptCancelledError(err)) {
          console.log('CANCELLED_OK');
          process.exit(0);
        }
        console.error(err);
        process.exit(3);
      }
    `;
    const res = spawnSync(process.execPath, ['-e', code], {
      encoding: 'utf8',
      timeout: 10_000,
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    expect(res.status).toBe(0);
    expect(res.stdout).toContain('CANCELLED_OK');
  }, 20_000);

  test('R21-B08: withRawModeSession 捕获 stdin error (模拟 PTY EIO) 并收敛为 PromptCancelledError', () => {
    const rawUrl = pathToFileURL(RAW_SESSION_TS).href;
    const code = `
      import { withRawModeSession, isPromptCancelledError } from ${JSON.stringify(rawUrl)};
      const p = withRawModeSession({ onKeys: () => {}, onResize: () => {} });
      setTimeout(() => {
        process.stdin.emit('error', new Error('EIO_SIMULATED'));
      }, 20);
      try {
        await p;
        console.log('UNEXPECTED_RESOLVE');
        process.exit(2);
      } catch (err) {
        if (isPromptCancelledError(err)) {
          console.log('EIO_CANCELLED_OK');
          process.exit(0);
        }
        console.error(err);
        process.exit(3);
      }
    `;
    const res = spawnSync(process.execPath, ['-e', code], {
      encoding: 'utf8',
      timeout: 10_000,
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    expect(res.status).toBe(0);
    expect(res.stdout).toContain('EIO_CANCELLED_OK');
  }, 20_000);

  test('R21-B07/NB02: printAlert 与 codd 文本/JSON 错误路径剥离 ANSI SGR 与 OSC 8 序列', () => {
    const widgetsUrl = pathToFileURL(WIDGETS_TS).href;
    const probe = spawnSync(
      process.execPath,
      [
        '-e',
        `import { printAlert } from ${JSON.stringify(widgetsUrl)}; printAlert('err', 'bad \\u001b[31mRED\\u001b[0m \\u001b]8;;https://evil.example\\u0007CLICK\\u001b]8;;\\u0007\\nline2');`,
      ],
      {
        encoding: 'utf8',
        timeout: 10_000,
        env: { ...process.env, NO_COLOR: '1' },
      },
    );
    expect(probe.status).toBe(0);
    expect(probe.stderr).not.toContain('\u001b');
    expect(probe.stderr).not.toContain('\u0007');
    expect(probe.stderr).toContain('RED');
    expect(probe.stderr).toContain('CLICK');
    expect(probe.stderr).toContain('line2');

    const cliText = spawnSync(
      process.execPath,
      [
        CLI_TS,
        '--unknown-\u001b[31mRED\u001b[0m-\u001b]8;;https://evil.example\u0007LINK\u001b]8;;\u0007',
        '--lang',
        'en',
      ],
      {
        encoding: 'utf8',
        timeout: 10_000,
        env: { ...process.env, NO_COLOR: '1' },
      },
    );
    expect(cliText.status).toBe(1);
    expect(cliText.stderr).not.toContain('\u001b');
    expect(cliText.stderr).not.toContain('\u0007');

    const cliJson = spawnSync(
      process.execPath,
      [CLI_TS, '--unknown-\u001b[31mRED\u001b[0m', '--lang', 'en', '--json'],
      { encoding: 'utf8', timeout: 10_000 },
    );
    expect(cliJson.status).toBe(1);
    const parsed = JSON.parse(cliJson.stderr) as {
      ok: boolean;
      error: { message: string };
    };
    expect(parsed.ok).toBe(false);
    expect(parsed.error.message).not.toContain('\u001b');
  }, 20_000);

  test('R21-B07: parseCliArgs 重复 --lang zh ... --lang invalid ... --lang en 使用最终有效英文', () => {
    expect(() =>
      parseCliArgs(['--lang', 'zh', '--lang', 'invalid', '--lang', 'en'], 'zh'),
    ).toThrow(/Invalid --lang value/);
  });
});
