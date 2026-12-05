/**
 * `@iyowei/cli-i18n` 安全与契约加固回归测试:
 * - Windows `reg.exe` 仅解析 `%SystemRoot%\System32\reg.exe` 绝对路径 (防 cwd 劫持);
 * - `CLIS_LANG=en` 下执行 `lang zh [--json]` 如实汇报 `suite-env` 且零中文泄漏;
 * - `lang zh --lang en` / `lang en --lang zh` 确认摘要行严格遵守当前 `locale`。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  mkdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  classifyLocaleTag,
  detectSystemLocale,
  parseRegQueryValue,
  resolveWindowsRegExe,
} from './detect.ts';
import {
  displayWidth,
  formatLangHelp,
  resolveLangConfigPath,
  resolveSafeHomeDir,
  runLangCommand,
  stripLangArgs,
  writePersistedLang,
} from './index.ts';
import { readPersistedLang } from './resolve.ts';
import { assertSafeLangPath, writeLangFileAtomic } from './safe-fs.ts';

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

  test('HOME 为空或相对路径时 resolveSafeHomeDir / resolveLangConfigPath 严格 fail-closed 绝不穿透宿主机 (R2-B01 / R4-B07)', () => {
    expect(
      resolveLangConfigPath({
        toolName: 'demo',
        platform: 'linux',
        env: { HOME: '' },
      }),
    ).toBe('');
    expect(
      resolveSafeHomeDir({
        platform: 'linux',
        env: { HOME: '' },
      }),
    ).toBe('');
    expect(
      resolveSafeHomeDir({
        platform: 'linux',
        env: { HOME: '.' },
      }),
    ).toBe('');
    expect(
      resolveSafeHomeDir({
        platform: 'linux',
        env: { HOME: 'relative/dir' },
      }),
    ).toBe('');
    expect(
      resolveSafeHomeDir({
        platform: 'win32',
        env: { USERPROFILE: '' },
      }),
    ).toBe('');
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

    // R3-B09: 位置参数混用 --help 同样拒收
    const posErrs: string[] = [];
    const posCode = runLangCommand({
      toolName: 'demo',
      binName: 'demo',
      argv: ['bogus', '--help', '--json'],
      flag: 'en',
      supportsJson: true,
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'en' },
      out: () => {},
      err: (line) => posErrs.push(line),
    });
    expect(posCode).toBe(1);
    expect(JSON.parse(posErrs.join('\n'))).toMatchObject({
      ok: false,
      error: { code: 'INVALID_ARGUMENT' },
    });
  });
});

describe('cli-i18n 第 3 轮安全与契约加固回归', () => {
  test('R3-B03/B05/B09: 软链防越界写、win32 显式 homedir 隔离、带值旗标 --lang 提取与长 binName 80 列帮助', () => {
    // Windows 显式 homedir 不得被宿主 env.USERPROFILE / 外部 APPDATA 穿透
    expect(
      resolveLangConfigPath({
        toolName: 'sweep',
        platform: 'win32',
        homedir: 'C:\\sandbox',
        env: {
          USERPROFILE: 'C:\\Users\\real',
          APPDATA: 'C:\\Users\\real\\AppData\\Roaming',
        },
      }),
    ).toBe('C:\\sandbox\\AppData\\Roaming\\sweep\\lang.json');

    // win32 大小写无关 env + HOMEDRIVE/HOMEPATH 回退
    expect(
      resolveSafeHomeDir({
        platform: 'win32',
        env: { UserProfile: 'D:\\Users\\alice' },
      }),
    ).toBe('D:\\Users\\alice');
    expect(
      resolveSafeHomeDir({
        platform: 'win32',
        env: { HomeDrive: 'E:', HomePath: '\\Users\\bob' },
      }),
    ).toBe('E:\\Users\\bob');

    // GNU LANGUAGE 多段跳过中性段 + /etc/default/locale 优先级
    expect(classifyLocaleTag('C:zh_CN')).toBe('zh');
    const etcDir = makeTempDir();
    mkdirSync(join(etcDir, 'default'), { recursive: true });
    writeFileSync(
      join(etcDir, 'default', 'locale'),
      'LANG="en_US.UTF-8"\nLC_MESSAGES="zh_CN.UTF-8"\n',
      'utf8',
    );
    expect(
      detectSystemLocale({
        platform: 'linux',
        env: { CLIS_TEST_OS_LOCALE: '' },
        etcDir,
      }).locale,
    ).toBe('zh');

    // 带值旗标缺值后接 --lang en 正确提取语言并保留非值旗标占位 --lang=en (不吞后续 --)
    const s = stripLangArgs(['-c', '--lang', 'en', '--json'], {
      valueFlags: new Set(['-c']),
    });
    expect(s.lang).toBe('en');
    expect(s.argv).toEqual(['-c', '--lang=en', '--json']);

    // 长 binName (>= 12 字符) 的 lang --help 保持每行 <= 80 列
    const longHelp = formatLangHelp({
      binName: 'single-probe-tool',
      envVarName: 'SINGLE_PROBE_TOOL_LANG',
      configPath: '/home/u/.config/single-probe-tool/lang.json',
      locale: 'en',
      homedir: '/home/u',
      supportsJson: true,
    });
    for (const line of longHelp.split('\n')) {
      expect(line.length).toBeLessThanOrEqual(80);
    }

    if (process.platform !== 'win32') {
      const base = realpathSync(makeTempDir());
      const victim = join(base, 'victim.txt');
      writeFileSync(victim, 'SECRET', 'utf8');
      const linkDir = join(base, 'cfg');
      mkdirSync(linkDir, { recursive: true });
      const linkPath = join(linkDir, 'lang.json');
      symlinkSync(victim, linkPath);
      expect(() => writePersistedLang(linkPath, 'en')).toThrow(/symlink/i);
      expect(readFileSync(victim, 'utf8')).toBe('SECRET');
    }
  });

  test('R5-B07 / NB-02: 32 字符上限 binName 的 lang --help 中英全行 <= 80 列, 且根路径被 assertSafeLangPath 拦截', () => {
    const bin32 = 'thirty-two-char-limit-tool-12345';
    const env32 = 'THIRTY_TWO_CHAR_LIMIT_TOOL_12345_LANG';
    for (const locale of ['en', 'zh'] as const) {
      const help = formatLangHelp({
        binName: bin32,
        envVarName: env32,
        configPath: `/home/u/.config/${bin32}/lang.json`,
        locale,
        homedir: '/home/u',
        supportsJson: true,
        docsUrl: `https://github.com/iyowei/clis/tree/main/packages/${bin32}-cli#readme`,
      });
      for (const line of help.split('\n')) {
        if (/^\s+https?:\/\/\S+$/.test(line)) continue;
        expect(displayWidth(line), `${locale}: ${line}`).toBeLessThanOrEqual(
          80,
        );
      }
    }
    expect(() => assertSafeLangPath('/')).toThrow();
    expect(() => assertSafeLangPath('/tmp/..')).toThrow();
    // R6-B04 / R6-B05: Win32 空 USERPROFILE 不穿透 HOMEDRIVE/HOMEPATH; 设备路径与 sub/.. 拒落盘
    expect(
      resolveSafeHomeDir({
        platform: 'win32',
        env: { USERPROFILE: '', HOMEDRIVE: 'C:', HOMEPATH: '\\Users\\alice' },
      }),
    ).toBe('');
    expect(
      resolveSafeHomeDir({ platform: 'win32', env: { HOMEDRIVE: 'C:' } }),
    ).toBe('');
    expect(() => assertSafeLangPath('//?/C:/Windows/lang.json')).toThrow();
    expect(() => assertSafeLangPath('/\\?\\C:\\Windows\\lang.json')).toThrow();
    const probeDir = makeTempDir();
    const dotDotPath = `${probeDir}/never-created/sub/..`;
    expect(() => writePersistedLang(dotDotPath, 'en')).toThrow();
    expect(() => readFileSync(join(probeDir, 'never-created'))).toThrow();
    expect(
      resolveLangConfigPath({
        toolName: 'sweep',
        platform: 'win32',
        homedir: '',
        env: {
          USERPROFILE: 'C:\\Users\\alice',
          APPDATA: 'C:\\Users\\alice\\AppData\\Roaming',
        },
      }),
    ).toBe('');
    if (process.platform !== 'win32') {
      // R7-B01: POSIX 上 // 与含 \ 路径不得误判为 Win32 导致绕过软链守卫
      const r7Base = realpathSync(makeTempDir());
      const victimDir = join(r7Base, 'victim');
      const linkDir = join(r7Base, 'link');
      mkdirSync(victimDir, { recursive: true });
      symlinkSync(victimDir, linkDir);
      expect(() =>
        writePersistedLang(`/${linkDir}/sweep/lang.json`, 'en'),
      ).toThrow(/symlink/i);
      expect(() =>
        writePersistedLang(`${linkDir}/a\\b/sweep/lang.json`, 'en'),
      ).toThrow(/symlink/i);
      // R8-B02: POSIX 拒绝 C:/... 伪盘符路径绕过相对 ./C: 软链
      expect(() => assertSafeLangPath('C:/link/lang.json')).toThrow(
        /non-absolute/i,
      );
      expect(() =>
        writePersistedLang(
          resolveLangConfigPath({
            toolName: 'sweep',
            homedir: 'C:/link',
            platform: 'linux',
          }),
          'en',
        ),
      ).toThrow(/non-absolute/i);
    }
    // R8-B04: resolveLangConfigPath 保留原始未折叠 sym/.. 段, 且 XDG/APPDATA 含 .. 不得越出显式 homedir 沙箱
    expect(
      resolveLangConfigPath({
        toolName: 'sweep',
        platform: 'linux',
        env: { HOME: '/tmp/sym/../escaped' },
      }),
    ).toBe('/tmp/sym/../escaped/.config/sweep/lang.json');
    expect(
      resolveLangConfigPath({
        toolName: 'sweep',
        platform: 'win32',
        env: { USERPROFILE: 'C:\\sym\\..\\escaped' },
      }),
    ).toBe('C:\\sym\\..\\escaped\\AppData\\Roaming\\sweep\\lang.json');
    expect(
      resolveLangConfigPath({
        toolName: 'sweep',
        platform: 'linux',
        homedir: '/sandbox',
        env: { XDG_CONFIG_HOME: '/sandbox/../victim' },
      }),
    ).toBe('/sandbox/.config/sweep/lang.json');
    expect(
      resolveLangConfigPath({
        toolName: 'sweep',
        platform: 'win32',
        homedir: 'C:\\sandbox',
        env: { APPDATA: 'C:\\sandbox\\..\\victim' },
      }),
    ).toBe('C:\\sandbox\\AppData\\Roaming\\sweep\\lang.json');
  });

  test('R14-B05: nonexistent/.. 语言配置读写对称且 writeLangFileAtomic 自动 trim 不误写 cwd', () => {
    const base = realpathSync(makeTempDir());
    const ghostPath = `${join(base, 'nonexistent')}/../xdg/codd/lang.json`;
    writePersistedLang(ghostPath, 'en');
    expect(readPersistedLang(ghostPath)).toBe('en');
    expect(() => readFileSync(join(base, 'nonexistent'))).toThrow();

    const paddedTarget = join(base, 'padded', 'lang.json');
    writeLangFileAtomic(`  ${paddedTarget}  `, '{"lang":"zh"}\n');
    expect(readPersistedLang(paddedTarget)).toBe('zh');

    // NB-1: 同名普通文件自穿越 (<dir>/lang.json/../lang.json) 必须拒绝
    expect(() =>
      writePersistedLang(`${paddedTarget}/../lang.json`, 'en'),
    ).toThrow(/non-directory ancestor/i);
    expect(readPersistedLang(`${paddedTarget}/../lang.json`)).toBeNull();

    // R16-NB03: Win32 \\.\ 与 \\?\ 设备命名空间绝不误判为合法 UNC 家目录
    expect(
      resolveSafeHomeDir({
        platform: 'win32',
        env: { USERPROFILE: '\\\\.\\C:\\Users\\alice' },
      }),
    ).toBe('');
    expect(
      resolveSafeHomeDir({
        platform: 'win32',
        env: { USERPROFILE: '\\\\?\\C:\\Users\\alice' },
      }),
    ).toBe('');
  });
});
