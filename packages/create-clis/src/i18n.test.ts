/**
 * `create-clis` 中英双语帮助页排版与 `lang` 子命令端到端测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { displayWidth } from '@iyowei/cli-i18n';

import { createGitInitHook, createInstallHook } from './generate.ts';
import { formatHelpText } from './help.ts';

const CLI = fileURLToPath(new URL('./cli.ts', import.meta.url));
const tmpDirs: string[] = [];

afterEach(() => {
  for (const d of tmpDirs.splice(0)) {
    rmSync(d, { recursive: true, force: true });
  }
}, 30_000);

describe('create-clis 英文排版与独立语言偏好', () => {
  test('formatHelpText(en) 满足降级等价且全部行宽 <= 80 列', () => {
    const plain = formatHelpText(false, 'en');
    const colored = formatHelpText(true, 'en');
    const ansiRe = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*m`, 'g');
    expect(colored.replace(ansiRe, '')).toBe(plain);
    expect(plain).toContain('CLI Monorepo Scaffolder');
    expect(plain).toContain('lang');
    expect(plain).toContain('--lang <lang>');
    expect(plain).toContain(
      'https://github.com/iyowei/clis/tree/main/packages/create-clis',
    );

    const alignedSections = new Set([
      'Commands',
      'Template Variables',
      'Scaffold Options',
      'Notes',
    ]);
    let section = '';
    const cols = new Set<number>();
    for (const line of plain.split('\n')) {
      expect(displayWidth(line), `过宽行: ${line}`).toBeLessThanOrEqual(80);
      const trimmed = line.trim();
      if (/^  \S/.test(line)) {
        section = trimmed;
        continue;
      }
      if (!alignedSections.has(section) || trimmed === '') continue;
      const m = /^(    .+?)( {2,})(\S.*)$/.exec(line);
      expect(m, `未匹配英文两栏: ${line}`).not.toBeNull();
      cols.add(displayWidth(m![1]!.slice(4)) + m![2]!.length);
    }
    expect(cols.size).toBe(1);
  });

  test('中文系统下 create-clis lang en 持久化切换为英文且支持 --lang 单次覆盖', () => {
    const home = join(
      tmpdir(),
      `create-clis-i18n-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    );
    mkdirSync(home, { recursive: true });
    tmpDirs.push(home);

    const baseEnv = {
      ...process.env,
      HOME: home,
      USERPROFILE: home,
      APPDATA: join(home, 'AppData', 'Roaming'),
      NO_COLOR: '1',
      CLIS_TEST_OS_LOCALE: 'zh-Hans-CN',
    };

    const r1 = spawnSync('bun', [CLI, '--help'], {
      encoding: 'utf8',
      env: baseEnv,
      timeout: 20_000,
    });
    expect(r1.status).toBe(0);
    expect(r1.stdout).toContain('clis 集合仓脚手架');

    const r2 = spawnSync('bun', [CLI, 'lang', 'en'], {
      encoding: 'utf8',
      env: baseEnv,
      timeout: 20_000,
    });
    expect(r2.status).toBe(0);
    expect(r2.stdout).toContain('Language Updated');

    const r3 = spawnSync('bun', [CLI, '--help'], {
      encoding: 'utf8',
      env: baseEnv,
      timeout: 20_000,
    });
    expect(r3.status).toBe(0);
    expect(r3.stdout).toContain('CLI Monorepo Scaffolder');

    const r4 = spawnSync('bun', [CLI, '--help', '--lang', 'zh'], {
      encoding: 'utf8',
      env: baseEnv,
      timeout: 20_000,
    });
    expect(r4.status).toBe(0);
    expect(r4.stdout).toContain('clis 集合仓脚手架');

    // 前置 --lang 路由到 update / lang 子命令帮助页且零中文泄漏
    const cjkRe = /[\u4e00-\u9fff]/;
    const rUpd = spawnSync('bun', [CLI, '--lang', 'en', 'update', '--help'], {
      encoding: 'utf8',
      env: baseEnv,
      timeout: 20_000,
    });
    expect(rUpd.status).toBe(0);
    expect(rUpd.stdout).toContain('CREATE-CLIS UPDATE');
    expect(rUpd.stdout).not.toMatch(cjkRe);

    const rLang = spawnSync('bun', [CLI, '--lang', 'en', 'lang', '--help'], {
      encoding: 'utf8',
      env: baseEnv,
      timeout: 20_000,
    });
    expect(rLang.status).toBe(0);
    expect(rLang.stdout).toContain('CREATE-CLIS LANG');
    expect(rLang.stdout).not.toMatch(cjkRe);

    // 非空目录拒绝错误在英文模式下零中文残留
    const nonEmptyDir = join(home, 'occupied');
    mkdirSync(nonEmptyDir, { recursive: true });
    writeFileSync(join(nonEmptyDir, 'README.md'), '# occupied\n', 'utf8');
    const rNonEmpty = spawnSync(
      'bun',
      [CLI, '--lang', 'en', '--yes', '--owner', 'demo', nonEmptyDir],
      { encoding: 'utf8', env: baseEnv, timeout: 20_000 },
    );
    expect(rNonEmpty.status).toBe(1);
    expect(rNonEmpty.stderr).toContain('already exists and is not empty');
    expect(rNonEmpty.stderr).not.toMatch(cjkRe);

    const rNonEmptyJson = spawnSync(
      'bun',
      [
        CLI,
        '--lang',
        'en',
        '--yes',
        '--json',
        '--owner',
        'demo',
        '--tier',
        'core',
        '--no-git',
        '--no-install',
        nonEmptyDir,
      ],
      { encoding: 'utf8', env: baseEnv, timeout: 20_000 },
    );
    expect(rNonEmptyJson.status).toBe(1);
    expect(rNonEmptyJson.stdout).toBe('');
    expect(rNonEmptyJson.stderr).not.toMatch(cjkRe);
    expect(JSON.parse(rNonEmptyJson.stderr)).toMatchObject({
      ok: false,
      error: { code: 'TARGET_REJECTED' },
    });

    // 英文收尾钩子错误零中文泄漏
    const enoent = Object.assign(new Error('not found'), { code: 'ENOENT' });
    const failingSpawner = () => ({
      status: null,
      signal: null,
      error: enoent,
    });
    const noFallback = () => null;
    const runGit = () => createGitInitHook(failingSpawner, 'en')('/tmp/demo');
    const runInstall = () =>
      createInstallHook(failingSpawner, noFallback, 'en')('/tmp/demo');
    expect(runGit).toThrow(/git executable not found/);
    expect(runInstall).toThrow(/bun executable not found/);

    // 统一 --json 契约: --version --json / lang --json / 无 --yes 拒绝 JSON
    const rVerJson = spawnSync('bun', [CLI, '--version', '--json'], {
      encoding: 'utf8',
      env: baseEnv,
      timeout: 20_000,
    });
    expect(rVerJson.status).toBe(0);
    expect(JSON.parse(rVerJson.stdout)).toMatchObject({ ok: true });

    const rNeedYes = spawnSync('bun', [CLI, '--lang', 'en', '--json'], {
      encoding: 'utf8',
      env: baseEnv,
      timeout: 20_000,
    });
    expect(rNeedYes.status).toBe(1);
    expect(JSON.parse(rNeedYes.stderr)).toMatchObject({
      ok: false,
      error: { code: 'INVALID_ARGUMENT' },
    });
  }, 60_000);
});
