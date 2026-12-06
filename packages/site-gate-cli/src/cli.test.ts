/**
 * `@iyowei/site-gate-cli` 参数解析、--lang 锁定 (--locale 拒收)、帮助页 80 列、JSON 信封与双运行时启动器测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { displayWidth } from '@iyowei/cli-i18n';

import { parseArgs } from './args.ts';
import { runSiteGateCli } from './cli.ts';
import { helpText } from './help.ts';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BIN_MJS = join(PKG_ROOT, 'bin', 'site-gate.mjs');
const CJK_RE = /[\u4e00-\u9fff]/;
const ESC = String.fromCharCode(0x1b);
const ANSI_RE = new RegExp(`${ESC}\\[[0-9;]*m`);

const tmpDirs: string[] = [];
function allocTmp(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 20_000);

describe('参数解析与 ADR 0034 (--lang 锁定, 严拒 --locale)', () => {
  test('支持位置 URL、= 赋值、范围校验并拒绝 --locale', () => {
    const ok = parseArgs([
      'https://qipao.world',
      '--strict',
      '--preset=mobile',
      '--min-perf=98',
      '--min-a11y',
      '92',
      '--only=http,lighthouse',
      '--cold-gpu',
      '--no-report',
      '--json',
    ]);
    expect(ok.ok).toBe(true);
    if (ok.ok) {
      expect(ok.options.url).toBe('https://qipao.world');
      expect(ok.options.strict).toBe(true);
      expect(ok.options.presets).toEqual(['mobile']);
      expect(ok.options.minPerf).toBe(98);
      expect(ok.options.minA11y).toBe(92);
      expect(ok.options.only).toEqual(['http', 'lighthouse']);
      expect(ok.options.coldGpu).toBe(true);
      expect(ok.options.writeReports).toBe(false);
      expect(ok.options.json).toBe(true);
    }

    // 明确拒绝 --locale (不提供兼容别名)
    for (const bad of [['--locale', 'zh'], ['--locale=en']]) {
      const res = parseArgs(bad, 'en');
      expect(res.ok).toBe(false);
      if (!res.ok) expect(res.message).toContain('--lang');
    }

    // 布尔旗标拒绝 =value 赋值 (防 --strict=false 静默误开 strict)
    for (const badBool of [
      ['--strict=false'],
      ['--cold-gpu=0'],
      ['--no-report=false'],
      ['--yes=false'],
      ['--force=0'],
    ]) {
      expect(parseArgs(badBool, 'en').ok).toBe(false);
    }

    // 边界越界拒绝
    expect(parseArgs(['--min-perf', '101'], 'en').ok).toBe(false);
    expect(parseArgs(['--min-perf', '-1'], 'en').ok).toBe(false);
    expect(parseArgs(['--preset', 'tablet'], 'en').ok).toBe(false);
    expect(parseArgs(['--only', 'bogus'], 'en').ok).toBe(false);
    expect(parseArgs(['--timeout', '0'], 'en').ok).toBe(false);
  });
});

describe('帮助页 80 列与零 ANSI / 零 CJK 契约', () => {
  test('中英文帮助页严格 <= 80 显示列, NO_COLOR 零 ANSI, en 模式零 CJK', () => {
    for (const locale of ['zh', 'en'] as const) {
      const text = helpText('0.1.0', false, locale);
      expect(ANSI_RE.test(text)).toBe(false);
      expect(text).toContain('--json');
      expect(text).toContain('--strict');
      if (locale === 'en') {
        expect(CJK_RE.test(text)).toBe(false);
        expect(text).toContain('Exit Codes');
      } else {
        expect(text).toContain('退出码');
      }
      for (const line of text.split('\n')) {
        if (/^\s+https?:\/\//.test(line)) continue;
        expect(displayWidth(line)).toBeLessThanOrEqual(80);
      }
    }
  });
});

describe('CLI 子命令与确定性 JSON 信封', () => {
  test('--version / doctor / init / --locale 拒收与严格门禁失败信封', async () => {
    const out: string[] = [];
    const err: string[] = [];
    const hooks = {
      out: (line: string) => out.push(line),
      err: (line: string) => err.push(line),
      colorChannels: () => ({ stdout: false, stderr: false }),
      isInteractive: () => false,
      version: '0.1.0',
    };

    expect(await runSiteGateCli(['--version', '--json'], hooks)).toBe(0);
    expect(JSON.parse(out.join('\n'))).toEqual({ ok: true, version: '0.1.0' });

    out.length = 0;
    err.length = 0;
    expect(
      await runSiteGateCli(['--locale', 'en', '--lang', 'en', '--json'], hooks),
    ).toBe(1);
    expect(out).toEqual([]);
    const localeErr = JSON.parse(err.join('\n')) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(localeErr.ok).toBe(false);
    expect(localeErr.error.code).toBe('INVALID_ARGUMENT');
    expect(CJK_RE.test(localeErr.error.message)).toBe(false);

    // init 非交互缺 --yes 必须立刻拒绝不挂死
    const work = allocTmp('sg-cli-init-');
    mkdirSync(join(work, 'dist'), { recursive: true });
    writeFileSync(join(work, 'dist', 'index.html'), '<h1>ok</h1>');
    out.length = 0;
    err.length = 0;
    expect(
      await runSiteGateCli(['init', '--lang', 'en', '--json'], {
        ...hooks,
        cwd: work,
      }),
    ).toBe(1);
    expect(JSON.parse(err.join('\n')).error.code).toBe('CONFIRMATION_REQUIRED');

    // init --yes --json 写入配置且可二次覆盖 (--force)
    out.length = 0;
    err.length = 0;
    expect(
      await runSiteGateCli(['init', '--yes', '--lang', 'en', '--json'], {
        ...hooks,
        cwd: work,
      }),
    ).toBe(0);
    expect(existsSync(join(work, 'site-gate.config.json'))).toBe(true);
    const written = JSON.parse(
      readFileSync(join(work, 'site-gate.config.json'), 'utf8'),
    ) as {
      bridge: { type: string; dir: string };
    };
    expect(written.bridge).toEqual({ type: 'static', dir: 'dist' });

    // 重复 init 无 --force 必须拒写
    out.length = 0;
    err.length = 0;
    expect(
      await runSiteGateCli(['init', '--yes', '--lang', 'en', '--json'], {
        ...hooks,
        cwd: work,
      }),
    ).toBe(1);
    expect(JSON.parse(err.join('\n')).error.code).toBe('CONFIG_EXISTS');

    // doctor --json 返回完整只读体检
    out.length = 0;
    err.length = 0;
    expect(
      await runSiteGateCli(['doctor', '--lang', 'en', '--json'], {
        ...hooks,
        cwd: work,
      }),
    ).toBe(0);
    const docPayload = JSON.parse(out.join('\n')) as {
      ok: boolean;
      doctor: {
        lighthouse: { available: boolean };
        defaultBridge: { mode: string };
      };
    };
    expect(docPayload.ok).toBe(true);
    expect(docPayload.doctor.lighthouse.available).toBe(true);
    expect(docPayload.doctor.defaultBridge.mode).toBe('static');
  });

  test('bin/site-gate.mjs 真实子进程在隔离 HOME 下通过双语与 --json 契约', () => {
    const home = allocTmp('sg-home-');
    const env = {
      ...process.env,
      HOME: home,
      USERPROFILE: home,
      APPDATA: join(home, 'AppData', 'Roaming'),
      LOCALAPPDATA: join(home, 'AppData', 'Local'),
      XDG_CONFIG_HOME: join(home, '.config'),
      NO_COLOR: '1',
      TERM: 'dumb',
      LC_ALL: 'C',
      CI_SKIP_UPDATE_CHECK: '1',
    };
    const res = spawnSync(
      process.execPath,
      [BIN_MJS, 'doctor', '--lang', 'en', '--json'],
      {
        cwd: PKG_ROOT,
        env,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    expect(res.status).toBe(0);
    expect(res.stderr).toBe('');
    expect(CJK_RE.test(res.stdout)).toBe(false);
    const parsed = JSON.parse(res.stdout) as {
      ok: boolean;
      doctor: { lighthouse: { version: string } };
    };
    expect(parsed.ok).toBe(true);
    expect(parsed.doctor.lighthouse.version).toBe('13.7.0');
  });
});
