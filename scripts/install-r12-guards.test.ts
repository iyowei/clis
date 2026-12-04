/**
 * 一键安装脚本第 12 轮安全防线回归测试 (R12-B07 / R12-B08 / R12-B10 / NB-3)。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { join, resolve } from 'node:path';

import {
  buildHermeticPosixBin,
  runAsync,
} from './lib/install-test-fixtures.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';

const ROOT = resolve(import.meta.dir, '..');
const tempDirs: string[] = [];

function allocTmp(prefix: string): string {
  const d = makeTmpRoot(prefix);
  tempDirs.push(d);
  return d;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    rmSync(tempDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

describe('install.sh & install.ps1 安全不变量 (R12-B07/B08/B10 & NB-3)', () => {
  test('静态守门: 大小写无关 HTTPS 降级校验、顶层垫片覆盖 CLIS_ENTRY_ARGV1 与 PS $appFailed 非零退出', () => {
    const shText = readFileSync(join(ROOT, 'install.sh'), 'utf8');
    expect(shText).toContain('_reg_low=');
    expect(shText).toContain('_tar_low=');
    expect(shText).toContain('export CLIS_ENTRY_ARGV1="\\$0"');

    const ps1Text = readFileSync(join(ROOT, 'install.ps1'), 'utf8');
    expect(ps1Text).toContain('set "CLIS_ENTRY_ARGV1=%~f0"');
    expect(ps1Text).toContain('if ($appFailed)');
    expect(ps1Text).toContain(
      '^https://github\\.com/oven-sh/bun/releases/tag/(bun-v[A-Za-z0-9._-]+)$',
    );
  });

  if (process.platform !== 'win32') {
    test('POSIX 实测: install.sh --uninstall 拒绝外部悬空软链 HOME 与含 .. 的 HOME 删除宿主目录', async () => {
      const root = allocTmp('clis-r12-un-');
      const extDir = join(root, 'ext');
      const victimDir = join(root, 'victim');
      const victimApp = join(victimDir, 'apps', 'sweep');
      mkdirSync(extDir, { recursive: true });
      mkdirSync(victimApp, { recursive: true });
      const canary = join(victimApp, 'KEEP.txt');
      writeFileSync(canary, 'KEEP');
      const danglingHome = join(extDir, 'ghost-home-link');
      symlinkSync('../victim/ghost-user', danglingHome);

      const binPath = buildHermeticPosixBin(root, { includeRealBun: true });
      const baseEnv = {
        PATH: binPath,
        CLIS_INSTALL_HOME: victimDir,
        CLIS_BIN_DIR: join(root, 'bin'),
        CLIS_NON_INTERACTIVE: '1',
      };

      const unDangling = await runAsync(
        'sh',
        [join(ROOT, 'install.sh'), '--tool', 'sweep', '--uninstall'],
        { timeoutMs: 15_000, env: { ...baseEnv, HOME: danglingHome } },
      );
      expect(unDangling.status).not.toBe(0);
      expect(existsSync(canary)).toBe(true);

      const unDotDot = await runAsync(
        'sh',
        [join(ROOT, 'install.sh'), '--tool', 'sweep', '--uninstall'],
        {
          timeoutMs: 15_000,
          env: { ...baseEnv, HOME: `${root}/nonexistent/../victim` },
        },
      );
      expect(unDotDot.status).not.toBe(0);
      expect(existsSync(canary)).toBe(true);
    }, 30_000);
  }
});
