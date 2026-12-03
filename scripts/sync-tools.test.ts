/**
 * `tools.manifest.json`、`scripts/sync-tools.ts` 与 `scripts/new-tool.ts` 单源同步与零摩擦新增闭环测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { join, resolve } from 'node:path';

import { makeTmpRoot } from './lib/tmp-root.ts';
import {
  TOOLS_MANIFEST_FILENAME,
  loadToolsManifest,
  parseToolsManifest,
} from './lib/tools-manifest.ts';
import { buildNewToolSpec, scaffoldNewTool } from './new-tool.ts';
import { syncTools } from './sync-tools.ts';

const REPO_ROOT = resolve(import.meta.dir, '..');
const tmpDirs: string[] = [];

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
});

describe('tools.manifest.json 与 scripts/sync-tools.ts', () => {
  test('本仓 tools.manifest.json 校验通过且全部安装器与根脚本零漂移', () => {
    const manifest = loadToolsManifest(REPO_ROOT);
    expect(manifest.tools.length).toBeGreaterThanOrEqual(5);

    const res = syncTools({ root: REPO_ROOT, checkOnly: true });
    expect(res.errors).toEqual([]);
    expect(res.drifted).toEqual([]);
    expect(res.checkedFiles).toBe(manifest.tools.length * 2 + 2);
  });

  test('parseToolsManifest 拒绝非法前缀、非法平台与重复 id', () => {
    expect(() =>
      parseToolsManifest({
        schemaVersion: 1,
        repo: 'iyowei/clis',
        defaultBranch: 'main',
        tools: [
          {
            id: 'demo',
            bin: 'demo',
            package: 'demo',
            cliDir: 'packages/demo',
            envPrefix: 'bad-prefix',
            aliases: ['demo'],
            platforms: ['darwin'],
            entryFile: 'demo.mjs',
            distFile: 'cli.js',
            descZh: '演示',
            descEn: 'Demo',
          },
        ],
      }),
    ).toThrow(/envPrefix/);
  });
});

describe('scripts/new-tool.ts 零摩擦新增工具闭环', () => {
  test('buildNewToolSpec 校验命名规范并派生双包/单包元数据', () => {
    const dual = buildNewToolSpec({ name: 'port-scan' }, 'iyowei/clis');
    expect(dual.envPrefix).toBe('PORT_SCAN');
    expect(dual.apiPackage).toBe('@iyowei/port-scan');
    expect(dual.cliPackage).toBe('@iyowei/port-scan-cli');

    const single = buildNewToolSpec(
      { name: 'quick-init', single: true },
      'iyowei/clis',
    );
    expect(single.apiPackage).toBeUndefined();
    expect(single.cliPackage).toBe('quick-init');
    expect(() => buildNewToolSpec({ name: 'Bad_Name' }, 'iyowei/clis')).toThrow(
      /非法工具名/,
    );
  });

  test('在隔离模拟仓中执行 scaffoldNewTool 自动建双包、更新 tsconfig/manifest、生成启动器与安装器且 sync:tools --check 零漂移', () => {
    const root = makeTmpRoot('new-tool-e2e-');
    tmpDirs.push(root);

    writeFileSync(
      join(root, 'package.json'),
      JSON.stringify(
        { name: 'mock-clis', workspaces: ['packages/*'] },
        null,
        2,
      ),
    );
    writeFileSync(
      join(root, 'tsconfig.json'),
      '{\n  "compilerOptions": {\n    "paths": {\n      "@iyowei/cli-i18n": ["./packages/cli-i18n/src/index.ts"]\n    }\n  }\n}\n',
    );
    writeFileSync(join(root, 'LICENSE'), 'MIT\n');
    mkdirSync(join(root, 'packages/cli-i18n'), { recursive: true });
    writeFileSync(
      join(root, 'packages/cli-i18n/package.json'),
      JSON.stringify({
        name: '@iyowei/cli-i18n',
        version: '1.0.0',
        private: true,
      }),
    );
    writeFileSync(
      join(root, TOOLS_MANIFEST_FILENAME),
      JSON.stringify(
        {
          schemaVersion: 1,
          repo: 'iyowei/clis',
          defaultBranch: 'main',
          tools: [],
        },
        null,
        2,
      ),
    );
    writeFileSync(
      join(root, 'install.sh'),
      readFileSync(join(REPO_ROOT, 'install.sh'), 'utf8'),
    );
    writeFileSync(
      join(root, 'install.ps1'),
      readFileSync(join(REPO_ROOT, 'install.ps1'), 'utf8'),
    );

    const res = scaffoldNewTool({
      root,
      name: 'probe',
      descZh: '网络探针工具',
      descEn: 'Network probe CLI',
    });

    expect(existsSync(join(root, 'packages/probe/src/index.ts'))).toBe(true);
    expect(existsSync(join(root, 'packages/probe-cli/src/cli.ts'))).toBe(true);
    expect(existsSync(join(root, 'packages/probe-cli/bin/probe.mjs'))).toBe(
      true,
    );
    expect(existsSync(join(root, 'packages/probe-cli/bin/bunfig.toml'))).toBe(
      true,
    );
    expect(existsSync(join(root, 'packages/probe-cli/install.sh'))).toBe(true);
    expect(existsSync(join(root, 'packages/probe-cli/install.ps1'))).toBe(true);

    const tsText = readFileSync(join(root, 'tsconfig.json'), 'utf8');
    expect(tsText).toContain(
      '"@iyowei/probe": ["./packages/probe/src/index.ts"]',
    );

    const rootSh = readFileSync(join(root, 'install.sh'), 'utf8');
    expect(rootSh).toContain('PROBE_INSTALLER_URL');

    const check = syncTools({ root, checkOnly: true });
    expect(check.errors).toEqual([]);
    expect(check.drifted).toEqual([]);
    expect(res.spec.id).toBe('probe');
  });
});
