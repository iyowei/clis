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

import { parseRegQueryValue, resolveWindowsRegExe } from './detect.ts';
import {
  resolveLangConfigPath,
  resolveSafeHomeDir,
  runLangCommand,
} from './index.ts';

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

  test('HOME 为空或相对路径时 resolveSafeHomeDir / resolveLangConfigPath 绝不退化为 cwd/.config (R2-B01)', () => {
    const isAbs = (p: string): boolean =>
      p.startsWith('/') || /^[A-Za-z]:[/\\]/.test(p);
    const cfg = resolveLangConfigPath({
      toolName: 'demo',
      platform: 'linux',
      env: { HOME: '' },
    });
    if (cfg !== '') {
      expect(isAbs(cfg)).toBe(true);
    }
    expect(cfg.startsWith('.config')).toBe(false);
    const relHome = resolveSafeHomeDir({
      platform: 'linux',
      env: { HOME: 'relative/dir' },
    });
    expect(relHome === '' || isAbs(relHome)).toBe(true);
  });

  test('parseRegQueryValue 严格跳过空 REG_MULTI_SZ / REG_SZ, resolveWindowsRegExe 兼容 WINDIR (R2-B07)', () => {
    const emptyMulti =
      'HKEY_CURRENT_USER\\Control Panel\\Desktop\r\n    PreferredUILanguages    REG_MULTI_SZ    \r\n';
    expect(parseRegQueryValue(emptyMulti, 'PreferredUILanguages')).toBeNull();

    const populatedMulti =
      'HKEY_CURRENT_USER\\Control Panel\\Desktop\\MuiCached\r\n    MachinePreferredUILanguages    REG_MULTI_SZ    zh-CN\\0en-US\r\n';
    expect(
      parseRegQueryValue(populatedMulti, 'MachinePreferredUILanguages'),
    ).toBe('zh-CN');

    const localeSz =
      'HKEY_CURRENT_USER\\Control Panel\\International\r\n    LocaleName    REG_SZ    zh-Hans-CN\r\n';
    expect(parseRegQueryValue(localeSz, 'LocaleName')).toBe('zh-Hans-CN');

    expect(
      resolveWindowsRegExe(
        { WINDIR: 'D:\\Win' },
        (p) => p === 'D:\\Win\\System32\\reg.exe',
      ),
    ).toBe('D:\\Win\\System32\\reg.exe');
  });

  test('runLangCommand 在 --help 前拒绝未知选项 (R2-B10)', () => {
    const home = makeTempDir();
    const errs: string[] = [];
    const code = runLangCommand({
      toolName: 'demo',
      binName: 'demo',
      argv: ['--unknown-opt', '--help', '--json'],
      flag: 'en',
      supportsJson: true,
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'en' },
      out: () => {},
      err: (line) => errs.push(line),
    });
    expect(code).toBe(1);
    expect(JSON.parse(errs.join('\n'))).toMatchObject({
      ok: false,
      error: { code: 'INVALID_ARGUMENT' },
    });
  });
});
