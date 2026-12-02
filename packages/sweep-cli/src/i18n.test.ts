/**
 * `@iyowei/sweep-cli` 中英双语渲染、80 列行宽护栏与独立 `lang` 持久化端到端测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { displayWidth } from '@iyowei/cli-i18n';
import { POSIX_STYLE, WIN32_STYLE } from '@iyowei/sweep';

import {
  RUNNER_AVAILABILITY,
  runCli,
  writeConfig,
} from './cli.e2e.fixtures.ts';
import { helpText } from './help.ts';
import {
  localizeSweepReason,
  localizeSweepWarningText,
} from './i18n-messages.ts';
import { toRenderEntry } from './outcome.ts';
import { render } from './render.ts';

const tmpDirs: string[] = [];
afterEach(() => {
  for (const dir of tmpDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function makeTempDir(): string {
  const dir = join(
    tmpdir(),
    `sweep-i18n-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
  );
  mkdirSync(dir, { recursive: true });
  tmpDirs.push(dir);
  return dir;
}

describe('sweep-cli 英文排版与独立语言切换', () => {
  test('helpText(en) 满足 OF-10 降级等价且全部固定行 <= 80 列', () => {
    const plain = helpText(false, 'en');
    const colored = helpText(true, 'en');
    const ansiRe = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*m`, 'g');
    expect(colored.replace(ansiRe, '')).toBe(plain);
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

  test('render(en) 正确渲染英文预览与清理汇总', () => {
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
  });

  test('英文模式下扫描告警、安装树归因、安全复核与迁移失败原因零中文泄漏', () => {
    const cjkRe = /[\u4e00-\u9fff]/;
    const samples = [
      localizeSweepWarningText('根不存在, 已跳过: /tmp/missing', 'en'),
      localizeSweepWarningText('目录不可读, 已跳过: /tmp/secret', 'en'),
      localizeSweepWarningText(
        '体积统计失败 (权限不足, 无法读取): /tmp/a',
        'en',
      ),
      localizeSweepReason('位于 .bun 安装树目录', 'en'),
      localizeSweepReason('安全复核失败 (根被替换为符号链接): /tmp/x', 'en'),
      localizeSweepReason(
        '移入回收站失败 (EACCES) (目标: /tmp/a; 已保留原文件, 未执行永久删除)',
        'en',
      ),
      localizeSweepReason('包含无法自动无损迁移的未知字段: foo', 'en'),
    ];
    for (const s of samples) {
      expect(s).not.toMatch(cjkRe);
    }
    const entry = toRenderEntry(
      {
        target: '/Users/demo/.bun/cache/node_modules',
        project: '/Users/demo/.bun/cache',
        root: '/Users/demo',
        source: { kind: 'preset', name: 'node' },
        entryKind: 'dir',
        action: 'delete',
        inBatch: false,
        kind: 'suspect-install-tree',
        kindReason: '位于 .bun (家目录下的隐藏目录)',
        bytes: undefined,
        unmeasuredReason: '权限不足, 无法读取',
      },
      'en',
    );
    expect(entry.note).toContain('Suspect install tree: inside .bun');
    expect(entry.note).toContain('Size check failed: permission denied');
    expect(entry.note).not.toMatch(cjkRe);
  });

  const bunAvailable =
    RUNNER_AVAILABILITY.find((r) => r.runner === 'bun')?.available === true;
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
      void writeConfig;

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

      const r5 = runCli('bun', ['config', '--config', cfg, '--lang', 'zh'], {
        env,
      });
      expect(r5.status).toBe(0);
      expect(r5.stdout).toContain('配置 · 来源: --config 指定');

      // 统一 --json 契约: config / 预览 / 未知参数报错 JSON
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

      const rBadJson = runCli('bun', ['--bogus-json-flag', '--json'], { env });
      expect(rBadJson.status).toBe(1);
      expect(JSON.parse(rBadJson.stderr)).toMatchObject({
        ok: false,
        error: { code: 'INVALID_ARGUMENT' },
      });
    },
  );
});
