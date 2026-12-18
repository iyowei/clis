/**
 * create-clis 安全与格式化性能回归:
 * - `generateProject` 防御式词汇校验拒绝路径穿越/模板注入;
 * - `formatTree` 仅格式化实际变更/新建文件且产物保持 prettier 稳定态等价;
 * - `cleanInstallEnv` 剥离 BUN_OPTIONS / BUN_INSPECT_PRELOAD / NODE_PATH 劫持面;
 * - `bin/create-clis.mjs` 运行时版本探测带超时防挂死。
 */
import { describe, expect, test } from 'bun:test';

import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import type * as Prettier from 'prettier';

import { cleanInstallEnv, createInstallHook } from './generate-hooks.ts';
import { type HookSpawner, generateProject } from './generate.ts';
import type { Vocabulary } from './render.ts';
import { ORIGINAL } from './template-snapshot.ts';

const BASE_VOCAB: Vocabulary = {
  name: 'demo-app',
  scope: '@demo',
  binName: 'demo-app',
  owner: 'me',
  repoUrl: 'https://github.com/me/demo-app',
};

function withTempRoot<T>(
  prefix: string,
  fn: (root: string) => Promise<T>,
): Promise<T> {
  const root = mkdtempSync(join(tmpdir(), prefix));
  return fn(root).finally(() => rmSync(root, { recursive: true, force: true }));
}

describe('create-clis 词汇安全、格式化收口与运行环境加固', () => {
  test('generateProject 拒绝路径穿越/注入词汇且不写出目标之外的文件', async () => {
    await withTempRoot('create-clis-audit-vocab-', async (root) => {
      const tpl = join(root, 'tpl');
      mkdirSync(tpl, { recursive: true });
      writeFileSync(join(tpl, '.prettierrc'), '{ "singleQuote": true }\n');
      writeFileSync(join(tpl, 'README.md'), 'name: {{NAME}}\n');

      for (const bad of [
        { ...BASE_VOCAB, name: '../escape' },
        { ...BASE_VOCAB, binName: '../../evil' },
        { ...BASE_VOCAB, owner: 'me/../evil' },
        { ...BASE_VOCAB, repoUrl: 'https://github.com/me/demo?x=1' },
      ]) {
        await expect(
          generateProject({
            templateDir: tpl,
            targetDir: join(root, 'out'),
            vocabulary: bad,
            tier: 'standard',
            original: ORIGINAL,
            locale: 'en',
          }),
        ).rejects.toThrow(/Invalid vocabulary field/);
      }
    });
  });

  test('formatTree 仅格式化实际变更文件并保持产物 prettier 稳定态', async () => {
    await withTempRoot('create-clis-audit-format-', async (root) => {
      const tpl = join(root, 'tpl');
      const target = join(root, 'out');
      mkdirSync(tpl, { recursive: true });
      writeFileSync(join(tpl, '.prettierrc'), '{ "singleQuote": true }\n');
      writeFileSync(
        join(tpl, 'changed.ts'),
        "export const projectName = '{{NAME}}'\n",
      );
      writeFileSync(join(tpl, 'untouched.ts'), 'const untouched=1\n');
      writeFileSync(join(tpl, 'stable.ts'), 'export const kept = 1;\n');

      await generateProject({
        templateDir: tpl,
        targetDir: target,
        vocabulary: BASE_VOCAB,
        tier: 'standard',
        original: ORIGINAL,
        locale: 'en',
      });

      // 变更文件被格式化 (补齐分号)
      expect(readFileSync(join(target, 'changed.ts'), 'utf8')).toBe(
        "export const projectName = 'demo-app';\n",
      );
      // 未变更文件不进入格式化面 (保持模板原样)
      expect(readFileSync(join(target, 'untouched.ts'), 'utf8')).toBe(
        'const untouched=1\n',
      );
      expect(readFileSync(join(target, 'stable.ts'), 'utf8')).toBe(
        'export const kept = 1;\n',
      );

      // 产物中等价于全树格式化的稳定态
      const prettier = await import('prettier');
      const plugin = createRequire(import.meta.url).resolve(
        '@trivago/prettier-plugin-sort-imports',
      );
      const options: Prettier.Options = {
        singleQuote: true,
        plugins: [plugin],
      };
      for (const rel of ['changed.ts', 'stable.ts']) {
        const filePath = join(target, rel);
        const source = readFileSync(filePath, 'utf8');
        const formatted = await prettier.format(source, {
          ...options,
          filepath: filePath,
        });
        expect(formatted).toBe(source);
      }
    });
  }, 30_000);

  test('cleanInstallEnv 剥离 BUN_OPTIONS / BUN_INSPECT_PRELOAD / NODE_PATH 且透传给安装钩子', () => {
    const cleaned = cleanInstallEnv({
      BUN_OPTIONS: '--preload=./evil.ts',
      Bun_Inspect_Preload: './steal.ts',
      NODE_PATH: '/tmp/injected',
      KEEP_ME: 'ok',
      npm_execpath: '/tmp/npm',
      npm_lifecycle_event: 'postinstall',
    });
    expect(cleaned).toEqual({ KEEP_ME: 'ok' });

    const prev = {
      bunOptions: process.env.BUN_OPTIONS,
      bunPreload: process.env.BUN_INSPECT_PRELOAD,
      nodePath: process.env.NODE_PATH,
    };
    process.env.BUN_OPTIONS = '--preload=./evil.ts';
    process.env.BUN_INSPECT_PRELOAD = './steal.ts';
    process.env.NODE_PATH = '/tmp/injected';
    let seenEnv: Record<string, string> = {};
    const spawner: HookSpawner = (_cmd, _args, options) => {
      seenEnv = options.env;
      return { status: 0, signal: null };
    };
    try {
      createInstallHook(
        spawner,
        () => null,
        'en',
        true,
        'linux',
      )('/tmp/target');
      expect(seenEnv.BUN_OPTIONS).toBeUndefined();
      expect(seenEnv.BUN_INSPECT_PRELOAD).toBeUndefined();
      expect(seenEnv.NODE_PATH).toBeUndefined();
    } finally {
      if (prev.bunOptions === undefined) delete process.env.BUN_OPTIONS;
      else process.env.BUN_OPTIONS = prev.bunOptions;
      if (prev.bunPreload === undefined) delete process.env.BUN_INSPECT_PRELOAD;
      else process.env.BUN_INSPECT_PRELOAD = prev.bunPreload;
      if (prev.nodePath === undefined) delete process.env.NODE_PATH;
      else process.env.NODE_PATH = prev.nodePath;
    }
  });

  test('bin/create-clis.mjs 运行时探测超时快速失败', async () => {
    if (process.platform === 'win32') return;
    const launcherUrl = pathToFileURL(
      join(import.meta.dir, '../bin/create-clis.mjs'),
    ).href;
    const mod = (await import(launcherUrl)) as {
      available: (command: string, timeoutMs?: number) => boolean;
    };
    await withTempRoot('create-clis-audit-probe-', async (root) => {
      const hanging = join(root, 'hanging-runtime');
      writeFileSync(hanging, '#!/bin/sh\nsleep 5\n');
      chmodSync(hanging, 0o755);
      const started = Date.now();
      expect(mod.available(hanging, 150)).toBe(false);
      expect(Date.now() - started).toBeLessThan(3_000);
    });
  }, 15_000);
});
