/**
 * `tools.manifest.json`、`scripts/sync-tools.ts` 与 `scripts/new-tool.ts` 单源同步与零摩擦新增闭环测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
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
  renderApiBuildTs,
  renderApiIndexTs,
  renderCliEntryTs,
  renderCliPackageJson,
  renderCliReleaseScripts,
} from './lib/new-tool-templates.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';
import {
  TOOLS_MANIFEST_FILENAME,
  isNativeBinaryTool,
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
}, 15_000);

describe('tools.manifest.json 与 scripts/sync-tools.ts', () => {
  test('本仓 tools.manifest.json 校验通过且全部安装器与根脚本零漂移', () => {
    const manifest = loadToolsManifest(REPO_ROOT);
    expect(manifest.tools.length).toBeGreaterThanOrEqual(5);
    const bunTools = manifest.tools.filter((t) => !isNativeBinaryTool(t));
    const nativeTools = manifest.tools.filter((t) => isNativeBinaryTool(t));
    expect(nativeTools.some((t) => t.id === 'm3f')).toBe(true);
    const m3f = nativeTools.find((t) => t.id === 'm3f')!;
    expect(m3f.homebrew?.caveats).toContain('brew install --cask bambu-studio');

    const res = syncTools({ root: REPO_ROOT, checkOnly: true });
    expect(res.errors).toEqual([]);
    expect(res.drifted).toEqual([]);
    expect(res.checkedFiles).toBe(bunTools.length * 2 + 2);
  });

  test('parseToolsManifest 拒绝非法前缀、别名、帮助正则与 caveats', () => {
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
    // R8-B06: 拒绝非法 aliases (Shell/PS 注入字符)、含换行 testHelpMatch 与含独立 EOS 行 caveats
    const baseTool = {
      id: 'demo',
      bin: 'demo',
      package: 'demo',
      cliDir: 'packages/demo',
      envPrefix: 'DEMO',
      aliases: ['demo'],
      platforms: ['darwin'],
      entryFile: 'demo.mjs',
      distFile: 'cli.js',
      descZh: '演示',
      descEn: 'Demo',
    };
    expect(() =>
      parseToolsManifest({
        schemaVersion: 1,
        repo: 'iyowei/clis',
        defaultBranch: 'main',
        tools: [{ ...baseTool, aliases: ['demo);id'] }],
      }),
    ).toThrow(/aliases/);
    expect(() =>
      parseToolsManifest({
        schemaVersion: 1,
        repo: 'iyowei/clis',
        defaultBranch: 'main',
        tools: [
          {
            ...baseTool,
            homebrew: { desc: 'Demo', testHelpMatch: 'Usage\nexit 0' },
          },
        ],
      }),
    ).toThrow(/testHelpMatch/);
    expect(() =>
      parseToolsManifest({
        schemaVersion: 1,
        repo: 'iyowei/clis',
        defaultBranch: 'main',
        tools: [
          {
            ...baseTool,
            homebrew: { desc: 'Demo', caveats: 'ok\nEOS\nsystem("id")' },
          },
        ],
      }),
    ).toThrow(/caveats/);
    expect(() =>
      parseToolsManifest({
        schemaVersion: 1,
        repo: 'iyowei/clis',
        defaultBranch: 'main',
        tools: [
          {
            ...baseTool,
            homebrew: { desc: 'Demo', bundleMode: 'compiled-binary' },
          },
        ],
      }),
    ).toThrow(/bundleMode/);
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
    writeFileSync(
      join(root, 'README.md'),
      readFileSync(join(REPO_ROOT, 'README.md'), 'utf8'),
    );
    writeFileSync(
      join(root, 'README.zh-CN.md'),
      readFileSync(join(REPO_ROOT, 'README.zh-CN.md'), 'utf8'),
    );

    const res = scaffoldNewTool({
      root,
      name: 'probe',
      descZh: '网络探针工具',
      descEn: 'Network probe CLI',
    });

    expect(existsSync(join(root, 'packages/probe/src/index.ts'))).toBe(true);
    expect(existsSync(join(root, 'packages/probe/src/index.test.ts'))).toBe(
      true,
    );
    expect(existsSync(join(root, 'packages/probe-cli/src/cli.ts'))).toBe(true);
    expect(existsSync(join(root, 'packages/probe-cli/src/cli.test.ts'))).toBe(
      true,
    );
    expect(readFileSync(join(root, 'README.md'), 'utf8')).toContain(
      'packages/probe-cli/README.md',
    );
    expect(readFileSync(join(root, 'README.zh-CN.md'), 'utf8')).toContain(
      'packages/probe-cli/README.zh-CN.md',
    );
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

    // R4-B10: 常规单包名与合法 22 字符长双包名落盘后须直接通过 bun fmt --check (沿用真实 .prettierrc)
    writeFileSync(
      join(root, '.prettierrc'),
      readFileSync(join(REPO_ROOT, '.prettierrc'), 'utf8'),
    );
    const singleRes = scaffoldNewTool({
      root,
      name: 'demo-single',
      single: true,
      descZh: '单包测试',
      descEn: 'Single test',
    });
    const longRes = scaffoldNewTool({
      root,
      name: 'a123456789012345678901',
      descZh: '边界长名',
      descEn: 'Boundary long name',
    });
    const touchedFiles = [
      ...new Set([
        ...singleRes.createdFiles,
        ...singleRes.updatedFiles,
        ...longRes.createdFiles,
        ...longRes.updatedFiles,
      ]),
    ].filter((f) => /\.(?:[cm]?ts|[cm]?js|json|md)$/.test(f));
    const fmtRes = spawnSync(
      process.execPath,
      ['fmt', '--check', ...touchedFiles],
      {
        cwd: root,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 30_000,
      },
    );
    expect(fmtRes.status, `${fmtRes.stdout}\n${fmtRes.stderr}`).toBe(0);

    // R6-B06 / R7-B05: 描述含单/双引号、$100/$&/$'/$` 与 $(id) 元字符时安全转义且无 JS replace $ 展开破坏
    scaffoldNewTool({
      root,
      name: 'quote-meta',
      single: true,
      macosOnly: true,
      descZh: '开发者的\'快捷\'"工具" $100 $& $(id)',
      descEn: 'Developer\'s "CLI" $100 $& $\' $` $(id)',
    });
    const quoteCli = readFileSync(
      join(root, 'packages/quote-meta/src/cli.ts'),
      'utf8',
    );
    expect(quoteCli).toContain(`Developer\\'s "CLI" $100`);
    const quoteSh = readFileSync(join(root, 'install.sh'), 'utf8');
    expect(quoteSh).toContain('\\"CLI\\" \\$100 \\$& \\$\' \\$\\` \\$(id)');
    expect(quoteSh).not.toContain('GENERATED_TOOLS_HELP_TOOLS_EN00');
    const quotePs1 = readFileSync(join(root, 'install.ps1'), 'utf8');
    expect(quotePs1).toContain("Developer''s");
    expect(quotePs1).not.toContain('GENERATED_TOOLS_MENU_EN00');
    const postQuoteCheck = syncTools({ root, checkOnly: true });
    expect(postQuoteCheck.errors).toEqual([]);
    expect(postQuoteCheck.drifted).toEqual([]);
    const macPs1 = readFileSync(
      join(root, 'packages/quote-meta/install.ps1'),
      'utf8',
    );
    expect(macPs1).not.toContain('is is macOS');
    expect(macPs1).not.toContain('Windows 不受支持, Windows 不受支持');
  }, 45_000);
});

function prepareNewToolTemplateFixture(root: string): {
  files: Array<readonly [string, string]>;
  cliEntry: string;
} {
  const spec = buildNewToolSpec(
    { name: 'probe', descZh: '网络探针工具', descEn: 'Network probe CLI' },
    'iyowei/clis',
  );
  const apiIndex = renderApiIndexTs(spec);
  const apiBuild = renderApiBuildTs(spec);
  const cliEntry = renderCliEntryTs(spec);
  const rel = renderCliReleaseScripts(spec);
  const files: Array<readonly [string, string]> = [
    ['packages/probe/src/index.ts', apiIndex],
    ['packages/probe/scripts/build.ts', apiBuild],
    ['packages/probe-cli/src/cli.ts', cliEntry],
    ['packages/probe-cli/scripts/release-artifact.ts', rel.releaseArtifact],
    [
      'packages/probe-cli/scripts/write-dist-manifest.ts',
      rel.writeDistManifest,
    ],
    ['packages/probe-cli/scripts/verify-release.ts', rel.verifyRelease],
  ];

  for (const dir of [
    'packages/probe/src',
    'packages/probe/scripts',
    'packages/probe-cli/src',
    'packages/probe-cli/scripts',
  ]) {
    mkdirSync(join(root, dir), { recursive: true });
  }
  for (const [relPath, content] of files) {
    writeFileSync(join(root, relPath), content);
  }
  writeFileSync(
    join(root, 'packages/probe-cli/package.json'),
    renderCliPackageJson(spec, { i18n: '1.0.0', updater: '1.0.0' }),
  );
  symlinkSync(
    join(REPO_ROOT, 'scripts'),
    join(root, 'scripts'),
    process.platform === 'win32' ? 'junction' : 'dir',
  );
  const repoPosix = REPO_ROOT.replaceAll('\\', '/');
  writeFileSync(
    join(root, 'tsconfig.json'),
    JSON.stringify(
      {
        extends: `${repoPosix}/tsconfig.json`,
        compilerOptions: {
          noEmit: true,
          typeRoots: [`${repoPosix}/node_modules/@types`],
          types: ['node'],
          paths: {
            '@iyowei/cli-i18n': [`${repoPosix}/packages/cli-i18n/src/index.ts`],
            '@iyowei/cli-tty': [`${repoPosix}/packages/cli-tty/src/index.ts`],
            '@iyowei/cli-updater': [
              `${repoPosix}/packages/cli-updater/src/index.ts`,
            ],
            '@iyowei/probe': ['./packages/probe/src/index.ts'],
          },
        },
        include: ['packages/**/*.ts'],
      },
      null,
      2,
    ),
  );
  return { files, cliEntry };
}

describe('new-tool-templates 双运行时与类型契约', () => {
  test('生成的源码与发布脚本通过真实 tsc 校验, import 无副作用且直跑可执行', () => {
    const root = makeTmpRoot('new-tool-typecheck-');
    tmpDirs.push(root);
    const { files, cliEntry } = prepareNewToolTemplateFixture(root);

    for (const [label, src] of files) {
      expect(src, `${label} 不应依赖 import.meta.dir`).not.toContain(
        'import.meta.dir',
      );
      expect(src, `${label} 不应依赖 import.meta.main`).not.toContain(
        'import.meta.main',
      );
    }
    expect(cliEntry).toContain('--lang <system|en|zh>');

    const tscPath = join(REPO_ROOT, 'node_modules', 'typescript', 'bin', 'tsc');
    const res = spawnSync(
      process.execPath,
      [tscPath, '-p', join(root, 'tsconfig.json')],
      {
        cwd: REPO_ROOT,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 30_000,
      },
    );
    expect(
      res.status,
      `new-tool 模板 tsc 校验失败:\n${res.stdout ?? ''}\n${res.stderr ?? ''}`,
    ).toBe(0);

    const importProbe = spawnSync(
      process.execPath,
      [
        '-e',
        `import { runCli } from ${JSON.stringify(join(root, 'packages/probe-cli/src/cli.ts'))}; console.log('IMPORTED_OK'); const code = await runCli(['--version', '--json']); if (code !== 0) process.exit(code);`,
      ],
      {
        cwd: root,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    expect(importProbe.status, importProbe.stderr).toBe(0);
    expect(importProbe.stdout).toContain('IMPORTED_OK');
    expect(importProbe.stdout).toContain('"version": "0.1.0"');
    expect(importProbe.stderr).toBe('');

    const directRun = spawnSync(
      process.execPath,
      [join(root, 'packages/probe-cli/src/cli.ts'), '--lang', 'en'],
      {
        cwd: root,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    expect(directRun.status, directRun.stderr).toBe(0);
    expect(directRun.stdout.trim()).toBe('probe is ready.');
  }, 30_000);
});
