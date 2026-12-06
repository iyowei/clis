/**
 * `@iyowei/rim-cli` 参数解析、--lang 锁定 (--locale 拒收)、帮助页 80 列、baseline、JSON 信封与双运行时启动器测试。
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
import { resolveRimColorChannels, runRimCli } from './cli.ts';
import { helpText } from './help.ts';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BIN_MJS = join(PKG_ROOT, 'bin', 'rim.mjs');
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
    rmSync(tmpDirs.pop()!, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 100,
    });
  }
}, 20_000);

describe('参数解析与 ADR 0034 (--lang 锁定, 严拒 --locale, --preset 与 --device 分离)', () => {
  test('支持位置 URL、= 赋值、可重复 --path、范围校验并拒绝 --locale 与误用 --preset', () => {
    const ok = parseArgs([
      'https://qipao.world',
      '--strict',
      '--preset=ci',
      '--device=mobile',
      '--path',
      '/',
      '--path=/en',
      '--min-perf=98',
      '--min-a11y',
      '92',
      '--only=proto,sec,perf',
      '--rule=sec:hsts,proto:html-br-budget',
      '--rule',
      'perf:mobile:long-tasks',
      '--cold-gpu',
      '--noise-retries=2',
      '--no-report',
      '--html=dist/summary.html',
      '--save-baseline',
      '--diff',
      '--allow-load',
      '--json',
    ]);
    expect(ok.ok).toBe(true);
    if (ok.ok) {
      expect(ok.options.url).toBe('https://qipao.world');
      expect(ok.options.strict).toBe(true);
      expect(ok.options.preset).toBe('ci');
      expect(ok.options.devices).toEqual(['mobile']);
      expect(ok.options.paths).toEqual(['/', '/en']);
      expect(ok.options.minPerf).toBe(98);
      expect(ok.options.minA11y).toBe(92);
      expect(ok.options.only).toEqual(['proto', 'sec', 'perf']);
      expect(ok.options.rules).toEqual([
        'sec:hsts',
        'proto:html-br-budget',
        'perf:mobile:long-tasks',
      ]);
      expect(ok.options.coldGpu).toBe(true);
      expect(ok.options.noiseRetries).toBe(2);
      expect(ok.options.writeReports).toBe(false);
      expect(ok.options.htmlReportPath).toBe('dist/summary.html');
      expect(ok.options.saveBaseline).toBe(true);
      expect(ok.options.diffBaseline).toBe(true);
      expect(ok.options.allowLoad).toBe(true);
      expect(ok.options.json).toBe(true);
    }

    // baseline 子命令解析
    const bList = parseArgs(['baseline', 'list', '--json']);
    expect(bList.ok).toBe(true);
    if (bList.ok) {
      expect(bList.options.command).toBe('baseline');
      expect(bList.options.baselineAction).toBe('list');
      expect(bList.options.json).toBe(true);
    }
    const bPrune = parseArgs(['baseline', 'prune', 'qipao.world', '--keep=5']);
    expect(bPrune.ok).toBe(true);
    if (bPrune.ok) {
      expect(bPrune.options.baselineAction).toBe('prune');
      expect(bPrune.options.baselineTarget).toBe('qipao.world');
      expect(bPrune.options.keep).toBe(5);
    }

    // 明确拒绝 --locale (不提供兼容别名)
    for (const bad of [['--locale', 'zh'], ['--locale=en']]) {
      const res = parseArgs(bad, 'en');
      expect(res.ok).toBe(false);
      if (!res.ok) expect(res.message).toContain('--lang');
    }

    // --preset 严格不重载 mobile/desktop
    expect(parseArgs(['--preset', 'mobile'], 'en').ok).toBe(false);
    expect(parseArgs(['--device', 'tablet'], 'en').ok).toBe(false);

    // 布尔旗标拒绝 =value 赋值 (防 --strict=false 静默误开 strict)
    for (const badBool of [
      ['--strict=false'],
      ['--local=false'],
      ['--cold-gpu=0'],
      ['--no-report=false'],
      ['--save-baseline=0'],
      ['--diff=0'],
      ['--allow-load=false'],
      ['--yes=false'],
      ['--force=0'],
    ]) {
      expect(parseArgs(badBool, 'en').ok).toBe(false);
    }

    // 边界越界拒绝
    expect(parseArgs(['--min-perf', '101'], 'en').ok).toBe(false);
    expect(parseArgs(['--min-perf', '-1'], 'en').ok).toBe(false);
    expect(parseArgs(['--only', 'bogus'], 'en').ok).toBe(false);
    expect(parseArgs(['--rule', '  ,  '], 'en').ok).toBe(false);
    expect(parseArgs(['--noise-retries', '6'], 'en').ok).toBe(false);
    expect(parseArgs(['--noise-retries', '-1'], 'en').ok).toBe(false);
    expect(parseArgs(['--timeout', '0'], 'en').ok).toBe(false);
    expect(parseArgs(['baseline', 'invalid'], 'en').ok).toBe(false);
  });
});

describe('帮助页 80 列与零 ANSI / 零 CJK 契约', () => {
  test('中英文帮助页严格 <= 80 显示列, NO_COLOR 零 ANSI, en 模式零 CJK', () => {
    for (const locale of ['zh', 'en'] as const) {
      const text = helpText('0.1.0', false, locale);
      expect(ANSI_RE.test(text)).toBe(false);
      expect(text).toContain('--json');
      expect(text).toContain('--strict');
      expect(text).toContain('--device');
      expect(text).toContain('--preset');
      expect(text).toContain('--rule');
      expect(text).toContain('--noise-retries');
      expect(text).toContain('baseline');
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
  test('--version / doctor (7类工具) / init (.rim.json) / baseline / --locale 拒收', async () => {
    const out: string[] = [];
    const err: string[] = [];
    const cacheDir = allocTmp('sg-cli-cache-');
    const hooks = {
      out: (line: string) => out.push(line),
      err: (line: string) => err.push(line),
      colorChannels: () => ({ stdout: false, stderr: false }),
      isInteractive: () => false,
      baselineCacheDir: cacheDir,
      version: '0.1.0',
    };

    expect(await runRimCli(['--version', '--json'], hooks)).toBe(0);
    expect(JSON.parse(out.join('\n'))).toEqual({ ok: true, version: '0.1.0' });

    out.length = 0;
    err.length = 0;
    expect(
      await runRimCli(['--locale', 'en', '--lang', 'en', '--json'], hooks),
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
      await runRimCli(['init', '--lang', 'en', '--json'], {
        ...hooks,
        cwd: work,
      }),
    ).toBe(1);
    expect(JSON.parse(err.join('\n')).error.code).toBe('CONFIRMATION_REQUIRED');

    // init --yes --json 写入 .rim.json
    out.length = 0;
    err.length = 0;
    expect(
      await runRimCli(['init', '--yes', '--lang', 'en', '--json'], {
        ...hooks,
        cwd: work,
      }),
    ).toBe(0);
    expect(existsSync(join(work, '.rim.json'))).toBe(true);
    const written = JSON.parse(
      readFileSync(join(work, '.rim.json'), 'utf8'),
    ) as {
      bridge: { type: string; dir: string };
    };
    expect(written.bridge).toEqual({ type: 'static', dir: 'dist' });

    // 重复 init 无 --force 必须拒写
    out.length = 0;
    err.length = 0;
    expect(
      await runRimCli(['init', '--yes', '--lang', 'en', '--json'], {
        ...hooks,
        cwd: work,
      }),
    ).toBe(1);
    expect(JSON.parse(err.join('\n')).error.code).toBe('CONFIG_EXISTS');

    // doctor --json 返回全部 7 类工具探测
    out.length = 0;
    err.length = 0;
    expect(
      await runRimCli(['doctor', '--lang', 'en', '--json'], {
        ...hooks,
        cwd: work,
      }),
    ).toBe(0);
    const docPayload = JSON.parse(out.join('\n')) as {
      ok: boolean;
      doctor: {
        lighthouse: { available: boolean };
        defaultBridge: { mode: string };
        adapters: Record<string, { name: string; installHint: string }>;
      };
    };
    expect(docPayload.ok).toBe(true);
    expect(docPayload.doctor.lighthouse.available).toBe(true);
    expect(docPayload.doctor.defaultBridge.mode).toBe('static');
    expect(Object.keys(docPayload.doctor.adapters).sort()).toEqual([
      'axe',
      'h2load',
      'lychee',
      'oha',
      'testssl',
    ]);

    // --preset quick --save-baseline + --diff + --html + baseline list/diff/prune 闭环
    const htmlOut = join(work, 'summary.html');
    for (let run = 0; run < 2; run += 1) {
      out.length = 0;
      err.length = 0;
      expect(
        await runRimCli(
          [
            '--preset',
            'quick',
            '--save-baseline',
            '--diff',
            '--html',
            htmlOut,
            '--lang',
            'en',
            '--json',
          ],
          { ...hooks, cwd: work },
        ),
      ).toBe(0);
    }
    expect(existsSync(htmlOut)).toBe(true);
    expect(readFileSync(htmlOut, 'utf8')).toContain('Content-Security-Policy');

    out.length = 0;
    expect(
      await runRimCli(['baseline', 'list', '--lang', 'en', '--json'], hooks),
    ).toBe(0);
    const listed = JSON.parse(out.join('\n')) as {
      ok: boolean;
      hosts: Array<{ host: string; entries: number }>;
    };
    expect(listed.ok).toBe(true);
    expect(listed.hosts.length).toBe(1);
    expect(listed.hosts[0]!.entries).toBe(2);
    const hostSlug = listed.hosts[0]!.host;

    // 两次本地运行落入同一稳定基线, baseline diff 必须成功对比
    out.length = 0;
    expect(
      await runRimCli(
        ['baseline', 'diff', hostSlug, '--lang', 'en', '--json'],
        hooks,
      ),
    ).toBe(0);
    const diffOut = JSON.parse(out.join('\n')) as {
      ok: boolean;
      diff: { host: string; previousTimestamp: string | null };
    };
    expect(diffOut.ok).toBe(true);
    expect(diffOut.diff.host).toBe(hostSlug);
    expect(diffOut.diff.previousTimestamp).not.toBeNull();

    out.length = 0;
    expect(
      await runRimCli(
        [
          'baseline',
          'prune',
          hostSlug,
          '--keep',
          '1',
          '--lang',
          'en',
          '--json',
        ],
        hooks,
      ),
    ).toBe(0);
    const pruned = JSON.parse(out.join('\n')) as {
      ok: boolean;
      result: { after: number };
    };
    expect(pruned.ok).toBe(true);
    expect(pruned.result.after).toBeLessThanOrEqual(1);
  });
});

describe('CLI 真实子进程与嵌套目录初始化契约', () => {
  test('init 支持嵌套 --config 子目录自动创建父目录', async () => {
    const work = allocTmp('sg-cli-nested-init-');
    const nestedCfg = join(work, 'nested', 'dir', '.rim.json');
    const out: string[] = [];
    const err: string[] = [];
    expect(
      await runRimCli(
        ['init', '--config', nestedCfg, '--yes', '--lang', 'en', '--json'],
        {
          cwd: work,
          out: (line) => out.push(line),
          err: (line) => err.push(line),
          colorChannels: () => ({ stdout: false, stderr: false }),
          isInteractive: () => false,
          version: '0.1.0',
        },
      ),
    ).toBe(0);
    expect(existsSync(nestedCfg)).toBe(true);
  });

  test('bin/rim.mjs 真实子进程在隔离 HOME 下通过双语与 --json 契约', () => {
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

    const envForRimColor = {
      ...env,
      TERM: 'xterm-256color',
      RIM_LANG: 'en',
      RIM_NO_COLOR: '1',
    };
    delete (envForRimColor as Record<string, string | undefined>).NO_COLOR;
    const envLangRes = spawnSync(process.execPath, [BIN_MJS, '--help'], {
      cwd: PKG_ROOT,
      env: envForRimColor,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 20_000,
    });
    expect(envLangRes.status).toBe(0);
    expect(CJK_RE.test(envLangRes.stdout)).toBe(false);
    expect(ANSI_RE.test(envLangRes.stdout)).toBe(false);
    expect(envLangRes.stdout).toContain('RIM');
  }, 30_000);

  test('RIM_NO_COLOR 在 TTY 通道下生效且 doctor --lang zh 零中英混杂回退文案', async () => {
    expect(
      resolveRimColorChannels(
        { TERM: 'xterm-256color' },
        { stdout: true, stderr: true },
      ),
    ).toEqual({ stdout: true, stderr: true });
    expect(
      resolveRimColorChannels(
        { TERM: 'xterm-256color', RIM_NO_COLOR: '1' },
        { stdout: true, stderr: true },
      ),
    ).toEqual({ stdout: false, stderr: false });
    expect(
      resolveRimColorChannels(
        { TERM: 'xterm-256color', RIM_NO_COLOR: '' },
        { stdout: true, stderr: true },
      ),
    ).toEqual({ stdout: true, stderr: true });

    const outZh: string[] = [];
    const errZh: string[] = [];
    expect(
      await runRimCli(['doctor', '--lang', 'zh'], {
        cwd: PKG_ROOT,
        out: (line) => outZh.push(line),
        err: (line) => errZh.push(line),
        colorChannels: () => ({ stdout: false, stderr: false }),
        deps: {
          resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
          resolveAdapterBin: () => null,
        },
      }),
    ).toBe(0);
    expect(errZh).toEqual([]);
    const zhDoctorText = outZh.join('\n');
    expect(zhDoctorText).toContain('内置 SSRF 链接/锚点扫描器');
    expect(zhDoctorText).not.toContain('SSRF link/anchor scanner');
  });
});
