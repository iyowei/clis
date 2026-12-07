/**
 * 双运行时冒烟: 在真实 Node.js 子进程中加载构建产物 `dist/index.js`,
 * 验证核心公开导出 (`runSelfUpdate` / `runSelfUninstall` / `isWithinDir` / `UPDATE_VALUE_FLAGS` / `UNINSTALL_VALUE_FLAGS`)
 * 在纯 Node 环境下无 Bun 专有 API 依赖。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const DIST_ENTRY = join(PKG_ROOT, 'dist', 'index.js');

const HAS_NODE =
  spawnSync('node', ['--version'], {
    stdio: 'ignore',
    timeout: 20_000,
  }).status === 0;

describe('cli-updater 双运行时冒烟 (Node.js 加载 dist/index.js)', () => {
  test.skipIf(!HAS_NODE)(
    '纯 Node 进程导入 dist/index.js 并执行 update/uninstall 帮助渲染与公开工具',
    () => {
      expect(existsSync(DIST_ENTRY)).toBe(true);
      const entryUrl = pathToFileURL(DIST_ENTRY).href;
      const script = `
        import * as updater from ${JSON.stringify(entryUrl)};
        const updateLines = [];
        const updateCode = await updater.runSelfUpdate({
          binName: 'demo',
          meta: {
            name: '@demo/demo-cli',
            version: '1.0.0',
            isPrivate: false,
            rawPackageRoot: '/mock/demo',
            packageRoot: '/mock/demo',
          },
          argv: ['--help'],
          io: { out: (l) => updateLines.push(l), err: () => {} },
        });
        const uninstallLines = [];
        const uninstallCode = await updater.runSelfUninstall({
          binName: 'demo',
          meta: {
            name: '@demo/demo-cli',
            version: '1.0.0',
            isPrivate: false,
            rawPackageRoot: '/mock/demo',
            packageRoot: '/mock/demo',
          },
          argv: ['--help'],
          io: { out: (l) => uninstallLines.push(l), err: () => {} },
        });
        process.stdout.write(JSON.stringify({
          updateCode,
          hasUpdateHelp: updateLines.join('\\n').includes('demo update'),
          uninstallCode,
          hasUninstallHelp: uninstallLines.join('\\n').includes('demo uninstall'),
          within: updater.isWithinDir('/a/b/c', '/a/b'),
          hasFlags: updater.UPDATE_VALUE_FLAGS.includes('--pm') && updater.UNINSTALL_VALUE_FLAGS.includes('--pm'),
        }));
      `;
      const res = spawnSync('node', ['--input-type=module', '-e', script], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      });
      expect(res.status, `${res.error?.message ?? ''}\n${res.stderr}`).toBe(0);
      const out = JSON.parse(res.stdout) as Record<string, unknown>;
      expect(out).toEqual({
        updateCode: 0,
        hasUpdateHelp: true,
        uninstallCode: 0,
        hasUninstallHelp: true,
        within: true,
        hasFlags: true,
      });
    },
    30_000,
  );
});
