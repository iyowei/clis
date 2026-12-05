/**
 * R21 `@iyowei/sweep` 破坏性白名单与跨端安全闸加固回归 (`R21-B01`/`B02`/`B03`/`NB05`):
 * - `include: ['.git']` / `['.GIT']` 绝不退化为 `[]` 触发全盘扫描删除;
 * - 公开安全闸默认模式 (`allowGeneralTargets: false`) 强制拦截 `.git`/`.GIT` 祖先段;
 * - `scan-parallel` 回压下钻透传 `style` 守卫 Windows `~/.GRADLE`, `includeCounts` 使用归一键, `hasGradleSibling` 支持 Windows 大小写折叠;
 * - Win32 DOS 保留设备名与三斜杠/`GLOBALROOT`/`\\?\C:` 扩展根纵深拒收。
 */
import { describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  POSIX_STYLE,
  WIN32_STYLE,
  createScanner,
  createSweeper,
  hasNodeModulesLeaf,
  hasSafeTargetLeaf,
  isFilesystemRootBody,
  validateTargets,
} from './index.ts';

describe('R21 sweep 白名单 fail-closed、.git 祖先段与 Windows .GRADLE 护栏', () => {
  test('R21-B01: include 仅含 .git/.GIT 保持白名单激活 (0 命中、0 删除), 绝不 fail-open 清空工作区', async () => {
    const tmp = realpathSync(mkdtempSync(join(tmpdir(), 'sweep-r21-b01-')));
    try {
      const appDir = join(tmp, 'app-a');
      const nm = join(appDir, 'node_modules');
      mkdirSync(nm, { recursive: true });
      writeFileSync(join(appDir, 'package.json'), '{"name":"app-a"}');
      writeFileSync(join(nm, 'index.js'), 'export default 1;');

      const sweeper = createSweeper({
        roots: [tmp],
        include: ['.git', '.GIT'],
        presets: { node: {} },
      });
      expect(sweeper.options.include).toEqual(['.git', '.GIT']);
      const report = await sweeper.run();
      expect(report.entries.length).toBe(0);
      expect(existsSync(nm)).toBe(true);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('R21-B02 & NB05: allowGeneralTargets=false 拦截 .git/.GIT 祖先段, 且拦截 Win32 保留设备名与扩展根变体', async () => {
    expect(hasNodeModulesLeaf('/ws/repo/.git/node_modules', POSIX_STYLE)).toBe(
      false,
    );
    expect(hasNodeModulesLeaf('/ws/repo/.GIT/node_modules', POSIX_STYLE)).toBe(
      false,
    );
    expect(
      hasNodeModulesLeaf('C:\\ws\\repo\\.GIT\\node_modules', WIN32_STYLE),
    ).toBe(false);

    // R21-NB05: DOS 保留设备名与扩展根形态
    for (const dev of ['CON', 'NUL', 'AUX.txt', 'COM1', 'LPT9.log']) {
      expect(hasSafeTargetLeaf(`C:\\ws\\proj\\${dev}`, WIN32_STYLE)).toBe(
        false,
      );
    }
    for (const root of [
      '///?/C:/',
      '\\\\?\\GLOBALROOT\\Device\\HarddiskVolume1\\',
      '\\\\?\\C:',
    ]) {
      expect(isFilesystemRootBody(root, WIN32_STYLE)).toBe(true);
    }

    const tmp = realpathSync(mkdtempSync(join(tmpdir(), 'sweep-r21-b02-')));
    try {
      const gitNm = join(tmp, 'repo', '.git', 'node_modules');
      mkdirSync(gitNm, { recursive: true });
      const res = await validateTargets([gitNm], {
        roots: [tmp],
        allowGeneralTargets: false,
      });
      expect(res.accepted.length).toBe(0);
      expect(res.rejected.length).toBe(1);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('R21-B03: WIN32_STYLE 下回压分支严禁下钻 ~/.GRADLE, includeCounts 归一计数且支持大写 BUILD.GRADLE', async () => {
    const tmp = realpathSync(mkdtempSync(join(tmpdir(), 'sweep-r21-b03-')));
    try {
      const fakeHome = join(tmp, 'home');
      const homeGradleSub = join(
        fakeHome,
        '.GRADLE',
        'caches',
        'pkg',
        'node_modules',
      );
      mkdirSync(homeGradleSub, { recursive: true });
      writeFileSync(
        join(fakeHome, '.GRADLE', 'caches', 'pkg', 'package.json'),
        '{}',
      );

      const scanner = createScanner();
      const homeRes = await scanner.scan({
        roots: [fakeHome],
        exclude: [],
        include: [],
        excludeExplicit: true,
        home: fakeHome,
        style: WIN32_STYLE,
        presets: { node: {}, java: {} },
        rules: [{ name: 'g', kind: 'dir', match: '.G*', action: 'trash' }],
      });
      expect(homeRes.hits.map((h) => h.target)).toEqual([]);

      // WIN32_STYLE 下大写 BUILD.GRADLE 与混写 include 计数
      const proj = join(tmp, 'Target');
      const projGradle = join(proj, '.gradle');
      mkdirSync(projGradle, { recursive: true });
      writeFileSync(join(proj, 'BUILD.GRADLE'), '// gradle');
      const projRes = await scanner.scan({
        roots: [tmp],
        exclude: ['.gradle'],
        include: ['target'],
        excludeExplicit: false,
        home: fakeHome,
        style: WIN32_STYLE,
        presets: { java: {} },
        rules: [{ name: 't', kind: 'dir', match: 'Target', action: 'trash' }],
      });
      expect(projRes.includeMatches).toEqual([{ name: 'target', hits: 1 }]);

      // 无冲突规则时, WIN32_STYLE 下项目级 .gradle + 大写 BUILD.GRADLE 可正常锚定
      const gradleRes = await scanner.scan({
        roots: [tmp],
        exclude: ['.gradle'],
        include: [],
        excludeExplicit: false,
        home: fakeHome,
        style: WIN32_STYLE,
        presets: { java: {} },
      });
      expect(gradleRes.hits.map((h) => h.target)).toContain(projGradle);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});
