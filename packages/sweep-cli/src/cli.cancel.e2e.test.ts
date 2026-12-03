/**
 * CLI 取消态与拒绝覆盖端到端契约 (双运行时 bun / node + 伪终端实跑):
 * 锁定首次向导 Ctrl+C / Ctrl+D 换行与无重复取消提示、`sweep init` / `sweep init --default`
 * 拒绝覆盖、以及 `sweep migrate` 取消时的品牌顶栏、缩进字形与零副作用保证。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join } from 'node:path';

import {
  PTY_TEST_TIMEOUT_MS,
  RUNNER_AVAILABILITY,
  createWorkspaceTracker,
  emptyHome,
  ptyAvailable,
  runPty,
} from './cli.e2e.fixtures.ts';

const { make, cleanup } = createWorkspaceTracker();
afterEach(cleanup, PTY_TEST_TIMEOUT_MS);

function seedExistingConfig(
  home: string,
  root: string,
): {
  cfgPath: string;
  original: string;
} {
  const cfgPath = join(home, '.config', 'sweep', 'config.json');
  mkdirSync(dirname(cfgPath), { recursive: true });
  const original = `${JSON.stringify({ version: 2, roots: [root], presets: { node: {} } }, null, 2)}\n`;
  writeFileSync(cfgPath, original);
  return { cfgPath, original };
}

for (const { runner, available } of RUNNER_AVAILABILITY) {
  describe(`cli e2e [${runner}] 取消态与拒绝覆盖`, () => {
    for (const [label, input] of [
      ['Ctrl+C', '\u0003'],
      ['Ctrl+D (EOF)', '\u0004'],
    ] as const) {
      test.skipIf(!available || !ptyAvailable)(
        `无配置首次向导按 ${label} 取消: 独立成行 + 空白呼吸、单条取消提示、零落盘且退出 0`,
        async () => {
          const workspace = await make({ projects: [{ dir: 'alpha' }] });
          const home = emptyHome(workspace);

          const { output, status } = await runPty(
            runner,
            [],
            [{ prompt: '[默认: ~]:', input }],
            { cwd: workspace.root, env: { HOME: home } },
          );

          expect(status).toBe(0);
          expect(output).toContain('▍ SWEEP  初始化向导');
          expect(output).toContain('? 扫描根 (逗号或空白分隔多个) [默认: ~]:');
          expect(output).toContain('  ! 已取消, 未写入配置 · 本次未执行清理');
          expect(output).not.toContain('配置未写入, 本次未执行清理');
          // macOS BSD script(1) 在管道 EOF 瞬间可能由 PTY 驱动回显自擦除的 "^D\b\b", 剥除该零宽控制回显后再校验呼吸空行
          const visibleOutput = output
            .replaceAll('^D\b\b', '')
            .replaceAll('^C\b\b', '');
          expect(visibleOutput).toMatch(
            /\[默认: ~\][^\r\n]*\r?\n\s*\r?\n  ! 已取消, 未写入配置 · 本次未执行清理/,
          );
          expect(
            existsSync(join(home, '.config', 'sweep', 'config.json')),
          ).toBe(false);
        },
        PTY_TEST_TIMEOUT_MS,
      );
    }

    for (const [args, expectedBanner] of [
      [['init'], '▍ SWEEP  初始化向导'],
      [['init', '--default'], '▍ SWEEP  初始化配置'],
    ] as const) {
      test.skipIf(!available || !ptyAvailable)(
        `sweep ${args.join(' ')} 已有配置拒绝覆盖: 展示中性「配置未变更」并保持原配置不动`,
        async () => {
          const workspace = await make({ projects: [{ dir: 'alpha' }] });
          const home = emptyHome(workspace);
          const { cfgPath, original } = seedExistingConfig(
            home,
            workspace.root,
          );

          const { output, status } = await runPty(
            runner,
            [...args],
            [{ prompt: '是否覆盖?', input: 'n\n' }],
            { cwd: workspace.root, env: { HOME: home } },
          );

          expect(status).toBe(0);
          expect(output).toContain(expectedBanner);
          expect(output).toContain('? 配置已存在');
          expect(output).toContain('  ░ 配置未变更');
          expect(readFileSync(cfgPath, 'utf8')).toBe(original);
        },
        PTY_TEST_TIMEOUT_MS,
      );
    }

    test.skipIf(!available || !ptyAvailable)(
      'sweep migrate 确认处拒绝迁移: 展示品牌顶栏与中性/警示取消提示、原配置无备份且未落盘',
      async () => {
        const workspace = await make({ projects: [{ dir: 'alpha' }] });
        const home = emptyHome(workspace);
        const legacyPath = join(
          home,
          '.config',
          'sweep-node-modules',
          'config.json',
        );
        mkdirSync(dirname(legacyPath), { recursive: true });
        const legacyOriginal = `${JSON.stringify({ roots: [workspace.root], exclude: [] }, null, 2)}\n`;
        writeFileSync(legacyPath, legacyOriginal);

        const { output, status } = await runPty(
          runner,
          ['migrate'],
          [{ prompt: '确认执行配置迁移?', input: 'n\n' }],
          { cwd: workspace.root, env: { HOME: home } },
        );

        expect(status).toBe(0);
        expect(output).toContain('▍ SWEEP  配置迁移');
        expect(output).toContain('? 确认执行配置迁移?');
        expect(output).toContain('  ! 已取消, 未迁移配置');
        expect(readFileSync(legacyPath, 'utf8')).toBe(legacyOriginal);
        expect(readdirSync(dirname(legacyPath))).toEqual(['config.json']);
        expect(existsSync(join(home, '.config', 'sweep', 'config.json'))).toBe(
          false,
        );
      },
      PTY_TEST_TIMEOUT_MS,
    );
  });
}
