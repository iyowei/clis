/**
 * `@iyowei/sweep-cli` 中英双语渲染、80 列行宽护栏、独立 `lang` 持久化与
 * `--lang en` / `--lang en --json` 零中文端到端测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, realpathSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { displayWidth } from '@iyowei/cli-i18n';
import {
  POSIX_STYLE,
  SweepError,
  WIN32_STYLE,
  classifyTarget,
  createSweeper,
  summarizeReport,
} from '@iyowei/sweep';

import { formatSweepPlanJson, formatSweepRunJson } from './cli-json.ts';
import { RUNNER_AVAILABILITY, runCli } from './cli.e2e.fixtures.ts';
import { helpText } from './help.ts';
import { formatSweepError } from './i18n-messages.ts';
import { outcomeResult, toRenderEntry } from './outcome.ts';
import { render } from './render.ts';

const CJK_RE = /[\u4e00-\u9fff]/;
const realpathNative = realpathSync.native ?? realpathSync;
const tmpDirs: string[] = [];

afterEach(() => {
  for (const dir of tmpDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 10_000);

function makeTempDir(): string {
  const dir = join(
    realpathNative(tmpdir()),
    `sweep-i18n-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
  );
  mkdirSync(dir, { recursive: true });
  tmpDirs.push(dir);
  return dir;
}

describe('sweep-cli 英文排版与原生双语透传', () => {
  test('helpText(en) 满足 OF-10 降级等价且全部固定行 <= 80 列', () => {
    const plain = helpText(false, 'en');
    const colored = helpText(true, 'en');
    const ansiRe = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*m`, 'g');
    expect(colored.replace(ansiRe, '')).toBe(plain);
    expect(plain).not.toMatch(CJK_RE);
    expect(plain).toContain('Multi-Stack Workspace Cleaner');
    expect(plain).toContain('lang');
    expect(plain).toContain('--lang <lang>');
    expect(plain).toContain(
      'https://github.com/iyowei/clis/tree/main/packages/sweep-cli',
    );

    for (const line of plain.split('\n')) {
      if (line.includes('Default Config')) continue;
      expect(displayWidth(line), `过宽行: ${line}`).toBeLessThanOrEqual(80);
    }
  });

  test('render(en) 正确渲染英文预览与清理汇总且零中文', () => {
    const preview = render({
      mode: 'preview',
      roots: ['/Users/demo/dev'],
      home: '/Users/demo',
      pathStyle: POSIX_STYLE,
      color: false,
      locale: 'en',
      entries: [
        {
          target: '/Users/demo/dev/app/node_modules',
          bytes: 104_857_600,
          project: 'app',
          suspect: false,
        },
      ],
    });
    expect(preview).toContain('▍ SWEEP  Preview · 1 root: ~/dev');
    expect(preview).toContain('Total 1 target · 100 MB   Pass --yes to clean');
    expect(preview).not.toMatch(CJK_RE);

    const executed = render({
      mode: 'execute',
      roots: ['/Users/demo/dev'],
      home: '/Users/demo',
      pathStyle: POSIX_STYLE,
      color: false,
      locale: 'en',
      releasedBytes: 104_857_600,
      entries: [
        {
          target: '/Users/demo/dev/app/node_modules',
          bytes: 104_857_600,
          project: 'app',
          suspect: false,
          ok: true,
          trashed: true,
        },
      ],
    });
    expect(executed).toContain('▍ SWEEP  Clean · 1 root: ~/dev');
    expect(executed).toContain(
      'Summary  1 cleaned (1 trashed) · freed 100 MB · 0 failed',
    );
    expect(executed).not.toMatch(CJK_RE);

    const winPreview = render({
      mode: 'preview',
      roots: ['C:\\Users\\demo\\dev'],
      home: 'C:\\Users\\demo',
      pathStyle: WIN32_STYLE,
      color: false,
      locale: 'en',
      entries: [
        {
          target: 'C:\\Users\\demo\\dev\\app\\node_modules',
          bytes: 104_857_600,
          project: 'app',
          suspect: false,
        },
      ],
    });
    expect(winPreview).toContain('▍ SWEEP  Preview · 1 root: ~\\dev');
    expect(winPreview).not.toMatch(CJK_RE);
  });

  test('formatSweepError / toRenderEntry / outcomeResult / JSON 消费原生英文 @iyowei/sweep 零中文', async () => {
    const err = new SweepError(
      'INVALID_ARGUMENT',
      'must contain absolute paths (field: roots)',
      { field: 'roots' },
    );
    const enrichedEn = formatSweepError(err, '/tmp/cfg.json', 'en');
    expect(enrichedEn).toBe(
      'must contain absolute paths (field: roots) (config: /tmp/cfg.json)',
    );
    expect(enrichedEn).not.toMatch(CJK_RE);

    const cls = classifyTarget('/Users/demo/.bun/cache/node_modules', {
      home: '/Users/demo',
      style: POSIX_STYLE,
      locale: 'en',
    });
    const entry = toRenderEntry(
      {
        target: '/Users/demo/.bun/cache/node_modules',
        project: '/Users/demo/.bun/cache',
        root: '/Users/demo',
        source: { kind: 'preset', name: 'node' },
        entryKind: 'dir',
        action: 'delete',
        inBatch: false,
        kind: cls.kind,
        kindReason: cls.reason,
        crossDevice: 'on-path',
        bytes: undefined,
        unmeasuredReason: 'permission denied',
      },
      'en',
    );
    expect(entry.note).toContain('Suspect install tree: inside .bun');
    expect(entry.note).toContain('Cross-device:');
    expect(entry.note).toContain('Size check failed: permission denied');
    expect(entry.note).not.toMatch(CJK_RE);

    const wsRoot = makeTempDir();
    mkdirSync(join(wsRoot, 'lib', 'node_modules'), { recursive: true });
    await Bun.write(join(wsRoot, 'lib', 'package.json'), '{}');
    const sweeper = createSweeper({
      roots: [wsRoot],
      exclude: [],
      home: wsRoot,
      presets: { node: {} },
      locale: 'en',
    });
    const plan = await sweeper.plan();
    expect(formatSweepPlanJson(plan, [])).not.toMatch(CJK_RE);
    const report = await sweeper.run();
    expect(outcomeResult(report.entries[0]!, 'en').error ?? '').not.toMatch(
      CJK_RE,
    );
    expect(formatSweepRunJson(report, summarizeReport(report), [])).not.toMatch(
      CJK_RE,
    );
  });
});

const bunAvailable =
  RUNNER_AVAILABILITY.find((r) => r.runner === 'bun')?.available === true;

describe('sweep-cli 端到端 --lang en 与 --lang en --json 零中文', () => {
  test.if(bunAvailable)(
    '中文系统下 sweep lang en 持久化切换为英文且支持 --lang 单次覆盖',
    async () => {
      const home = makeTempDir();
      const wsRoot = makeTempDir();
      const cfg = join(wsRoot, 'cfg.json');
      mkdirSync(join(wsRoot, 'proj', 'node_modules'), { recursive: true });
      await Bun.write(join(wsRoot, 'proj', 'package.json'), '{}');
      await Bun.write(
        cfg,
        JSON.stringify({
          version: 2,
          roots: [wsRoot],
          exclude: [],
          include: [],
          presets: { node: {} },
          rules: [],
        }),
      );

      const env = { HOME: home, CLIS_TEST_OS_LOCALE: 'zh-Hans-CN' };

      const r1 = runCli('bun', ['config', '--config', cfg], { env });
      expect(r1.status).toBe(0);
      expect(r1.stdout).toContain('配置 · 来源: --config 指定');

      const r2 = runCli('bun', ['lang', 'en'], { env });
      expect(r2.status).toBe(0);
      expect(r2.stdout).toContain('Language Updated');

      const r3 = runCli('bun', ['config', '--config', cfg], { env });
      expect(r3.status).toBe(0);
      expect(r3.stdout).toContain('Configuration · Source: --config flag');

      const r4 = runCli('bun', ['--config', cfg], { env });
      expect(r4.status).toBe(0);
      expect(r4.stdout).toContain('Preview · 1 root:');
      expect(r4.stdout).toContain('Pass --yes to clean');
      expect(r4.stdout).not.toMatch(CJK_RE);
      expect(r4.stderr).not.toMatch(CJK_RE);

      const r5 = runCli('bun', ['config', '--config', cfg, '--lang', 'zh'], {
        env,
      });
      expect(r5.status).toBe(0);
      expect(r5.stdout).toContain('配置 · 来源: --config 指定');

      const rCfgJson = runCli('bun', ['config', '--config', cfg, '--json'], {
        env,
      });
      expect(rCfgJson.status).toBe(0);
      expect(JSON.parse(rCfgJson.stdout)).toMatchObject({
        ok: true,
        source: 'flag',
        exists: true,
      });

      const rPrevJson = runCli('bun', ['--config', cfg, '--json'], { env });
      expect(rPrevJson.status).toBe(0);
      expect(JSON.parse(rPrevJson.stdout)).toMatchObject({
        ok: true,
        mode: 'preview',
      });
      expect(rPrevJson.stdout).not.toMatch(CJK_RE);
      expect(rPrevJson.stderr).not.toMatch(CJK_RE);

      const rBadJson = runCli('bun', ['--bogus-json-flag', '--json'], { env });
      expect(rBadJson.status).toBe(1);
      expect(JSON.parse(rBadJson.stderr)).toMatchObject({
        ok: false,
        error: { code: 'INVALID_ARGUMENT' },
      });
      expect(rBadJson.stderr).not.toMatch(CJK_RE);
    },
    30_000,
  );
});

describe('sweep-cli --lang en 与 --lang en --json 错误/告警/跳过全路径零中文', () => {
  test.if(bunAvailable)(
    '--lang en 与 --lang en --json 在缺配置、坏配置、疑似安装树、告警与执行/拒绝全路径零中文',
    async () => {
      const home = makeTempDir();
      const wsRoot = makeTempDir();
      const env = { HOME: home, CLIS_TEST_OS_LOCALE: 'zh-Hans-CN' };

      const assertNoCjk = (res: { stdout: string; stderr: string }): void => {
        expect(res.stdout).not.toMatch(CJK_RE);
        expect(res.stderr).not.toMatch(CJK_RE);
      };

      // 1. 显式缺失配置 & 平台默认缺失配置
      const missingCfg = join(wsRoot, 'no-such.json');
      for (const extra of [[], ['--json']]) {
        const res = runCli(
          'bun',
          ['--config', missingCfg, '--lang', 'en', ...extra],
          { env },
        );
        expect(res.status).toBe(1);
        assertNoCjk(res);
        if (extra.includes('--json')) {
          const payload = JSON.parse(res.stderr) as {
            ok: boolean;
            error: { code: string; message: string };
          };
          expect(payload.ok).toBe(false);
          expect(payload.error.code).toBe('CONFIG_ABSENT');
          expect(payload.error.message).not.toMatch(CJK_RE);
        }
      }

      for (const extra of [[], ['--json']]) {
        const res = runCli('bun', ['--lang', 'en', ...extra], { env });
        expect(res.status).toBe(1);
        assertNoCjk(res);
      }

      // 2. 损坏 JSON / 非法形状 / 相对根 INVALID_ARGUMENT
      const badJsonCfg = join(wsRoot, 'bad.json');
      await Bun.write(badJsonCfg, '{broken');
      const badShapeCfg = join(wsRoot, 'bad-shape.json');
      await Bun.write(
        badShapeCfg,
        JSON.stringify({ version: 2, presets: { node: { enabled: true } } }),
      );
      const relRootCfg = join(wsRoot, 'rel-root.json');
      await Bun.write(
        relRootCfg,
        JSON.stringify({
          version: 2,
          roots: ['relative/dir'],
          presets: { node: {} },
        }),
      );

      for (const cfgPath of [badJsonCfg, badShapeCfg, relRootCfg]) {
        for (const extra of [[], ['--json']]) {
          const res = runCli(
            'bun',
            ['--config', cfgPath, '--lang', 'en', ...extra],
            { env },
          );
          expect(res.status).toBe(1);
          assertNoCjk(res);
          if (extra.includes('--json')) {
            const payload = JSON.parse(res.stderr) as {
              ok: boolean;
              error: { message: string };
            };
            expect(payload.ok).toBe(false);
            expect(payload.error.message).not.toMatch(CJK_RE);
          }
        }
      }

      // 3. 疑似安装树 + 缺失根告警 + 正常项目: 预览与执行 (文本 + JSON)
      const missingRoot = join(wsRoot, 'absent-root');
      const projNm = join(wsRoot, 'app', 'node_modules');
      const suspectNm = join(wsRoot, 'lib', 'node_modules');
      mkdirSync(projNm, { recursive: true });
      mkdirSync(suspectNm, { recursive: true });
      await Bun.write(join(wsRoot, 'app', 'package.json'), '{}');
      await Bun.write(join(wsRoot, 'lib', 'package.json'), '{}');
      await Bun.write(join(projNm, 'index.js'), 'export {};');
      await Bun.write(join(suspectNm, 'index.js'), 'export {};');

      const mainCfg = join(wsRoot, 'main.json');
      await Bun.write(
        mainCfg,
        JSON.stringify({
          version: 2,
          roots: [wsRoot, missingRoot],
          exclude: [],
          include: [],
          presets: { node: {} },
          rules: [],
        }),
      );

      const previewText = runCli('bun', ['--config', mainCfg, '--lang', 'en'], {
        env,
      });
      expect(previewText.status).toBe(0);
      assertNoCjk(previewText);
      expect(previewText.stdout).toContain('Suspect install tree:');
      expect(previewText.stdout).toContain('skipped by default');
      expect(previewText.stderr).toContain('Skipped missing root:');

      const previewJson = runCli(
        'bun',
        ['--config', mainCfg, '--lang', 'en', '--json'],
        { env },
      );
      expect(previewJson.status).toBe(0);
      assertNoCjk(previewJson);
      const parsedPreview = JSON.parse(previewJson.stdout) as {
        ok: boolean;
        warnings: string[];
        skipped: Array<{ note: string }>;
        trailer: string[];
      };
      expect(parsedPreview.ok).toBe(true);
      expect(parsedPreview.warnings.length).toBe(1);
      expect(parsedPreview.skipped.length).toBe(1);
      expect(parsedPreview.trailer.length).toBe(1);

      const runText = runCli(
        'bun',
        ['--yes', '--config', mainCfg, '--lang', 'en'],
        { env },
      );
      expect(runText.status).toBe(1);
      assertNoCjk(runText);
      expect(runText.stdout).toContain('Skipped (pass --force to include)');

      // 重建常规项目以便验证 --yes --lang en --json
      mkdirSync(projNm, { recursive: true });
      await Bun.write(join(projNm, 'index.js'), 'export {};');

      const runJson = runCli(
        'bun',
        ['--yes', '--config', mainCfg, '--lang', 'en', '--json'],
        { env },
      );
      expect(runJson.status).toBe(1); // suspect skipped -> unprocessed = 1
      assertNoCjk(runJson);
      const parsedRun = JSON.parse(runJson.stdout) as {
        mode: string;
        status: string;
        warnings: string[];
      };
      expect(parsedRun.mode).toBe('execute');
      expect(parsedRun.status).toBe('executed');
      expect(parsedRun.warnings.length).toBe(1);

      // 4. 无法无损迁移配置 (version: 9) 的 migrate --lang en / --json
      const futureCfg = join(wsRoot, 'future.json');
      await Bun.write(
        futureCfg,
        JSON.stringify({ version: 9, roots: [wsRoot] }),
      );
      for (const extra of [[], ['--json']]) {
        const res = runCli(
          'bun',
          ['migrate', '--config', futureCfg, '--lang', 'en', ...extra],
          { env },
        );
        expect(res.status).toBe(1);
        assertNoCjk(res);
      }

      // 5. 符号链接根触发安全闸 BATCH_REJECTED (--lang en 与 --lang en --json)
      const linkTarget = makeTempDir();
      mkdirSync(join(linkTarget, 'pkg', 'node_modules'), { recursive: true });
      await Bun.write(join(linkTarget, 'pkg', 'package.json'), '{}');
      const symlinkRoot = join(wsRoot, 'sym-root');
      symlinkSync(linkTarget, symlinkRoot);
      const symCfg = join(wsRoot, 'sym.json');
      await Bun.write(
        symCfg,
        JSON.stringify({
          version: 2,
          roots: [symlinkRoot],
          exclude: [],
          presets: { node: {} },
        }),
      );
      for (const extra of [[], ['--json']]) {
        const res = runCli(
          'bun',
          ['--yes', '--config', symCfg, '--lang', 'en', ...extra],
          { env },
        );
        expect(res.status).toBe(1);
        assertNoCjk(res);
        if (extra.includes('--json')) {
          const payload = JSON.parse(res.stderr) as {
            error: { code: string; rejected: Array<{ message: string }> };
          };
          expect(payload.error.code).toBe('BATCH_REJECTED');
          expect(payload.error.rejected.length).toBeGreaterThan(0);
        }
      }
    },
    60_000,
  );
});
