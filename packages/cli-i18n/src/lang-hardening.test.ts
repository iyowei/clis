/**
 * `@iyowei/cli-i18n` 安全与契约加固回归测试:
 * - Windows `reg.exe` 仅解析 `%SystemRoot%\System32\reg.exe` 绝对路径 (防 cwd 劫持);
 * - `CLIS_LANG=en` 下执行 `lang zh [--json]` 如实汇报 `suite-env` 且零中文泄漏;
 * - `lang zh --lang en` / `lang en --lang zh` 确认摘要行严格遵守当前 `locale`。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { resolveWindowsRegExe } from './detect.ts';
import { runLangCommand } from './index.ts';

const tmpDirs: string[] = [];

function makeTempDir(): string {
  const dir = join(
    tmpdir(),
    `cli-i18n-harden-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
  );
  mkdirSync(dir, { recursive: true });
  tmpDirs.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of tmpDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 20_000);

describe('cli-i18n 安全与双语契约加固回归', () => {
  test('resolveWindowsRegExe 仅解析 %SystemRoot%\\System32\\reg.exe 绝对路径, 拒绝相对路径与裸名回退', () => {
    expect(
      resolveWindowsRegExe(
        { SystemRoot: 'D:\\Windows' },
        (p) => p === 'D:\\Windows\\System32\\reg.exe',
      ),
    ).toBe('D:\\Windows\\System32\\reg.exe');
    expect(
      resolveWindowsRegExe(
        { SystemRoot: '.' },
        (p) => p === 'C:\\Windows\\System32\\reg.exe',
      ),
    ).toBe('C:\\Windows\\System32\\reg.exe');
    expect(
      resolveWindowsRegExe({ SystemRoot: 'C:\\Windows' }, () => false),
    ).toBe(null);
  });

  test('CLIS_LANG=en 下 lang zh 如实报告 suite-env 且零中文, lang zh --lang en 摘要行零中文', () => {
    const home = makeTempDir();
    const jsonOut: string[] = [];
    const code1 = runLangCommand({
      toolName: 'demo',
      binName: 'demo',
      argv: ['zh', '--json'],
      supportsJson: true,
      homedir: home,
      env: { CLIS_LANG: 'en', CLIS_TEST_OS_LOCALE: 'en' },
      out: (l) => jsonOut.push(l),
      err: () => {},
    });
    expect(code1).toBe(0);
    expect(JSON.parse(jsonOut.join('\n'))).toMatchObject({
      ok: true,
      updated: true,
      savedPreference: 'zh',
      locale: 'en',
      preference: 'en',
      source: 'suite-env',
    });

    const textOut: string[] = [];
    const code2 = runLangCommand({
      toolName: 'demo',
      binName: 'demo',
      argv: ['zh'],
      flag: 'en',
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'en' },
      out: (l) => textOut.push(l),
      err: () => {},
    });
    expect(code2).toBe(0);
    expect(textOut.join('\n')).not.toMatch(/[\u4e00-\u9fff]/);

    const zhOut: string[] = [];
    const code3 = runLangCommand({
      toolName: 'demo',
      binName: 'demo',
      argv: ['en'],
      flag: 'zh',
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
      out: (l) => zhOut.push(l),
      err: () => {},
    });
    expect(code3).toBe(0);
    expect(zhOut.join('\n')).toContain('已保存偏好 (en)');
    expect(zhOut.join('\n')).not.toContain('Overrides Chinese');
  });
});
