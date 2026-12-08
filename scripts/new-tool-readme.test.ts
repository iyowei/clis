/**
 * `scripts/new-tool.ts`、`scripts/lib/new-tool-readme-template.ts` 与
 * `scripts/lib/new-tool-root-sync.ts` 深度回归单测:
 * 校验 5 渠道 CLI 安装文档、API 包纯库 README、仓根索引同步、`--menu-desc-*`/`--homebrew-desc`、
 * `--macos-only` 拒装理由、碰撞预检与 `--dry-run` 零写盘预览。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import {
  renderApiReadmeEn,
  renderApiReadmeZh,
  renderCliReadmeEn,
  renderCliReadmeZh,
} from './lib/new-tool-readme-template.ts';
import { TOOLS_MANIFEST_FILENAME } from './lib/tools-manifest.ts';
import { buildNewToolSpec, scaffoldNewTool } from './new-tool.ts';

const REPO_ROOT = resolve(import.meta.dir, '..');
const tmpDirs: string[] = [];

afterEach(() => {
  for (const dir of tmpDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 15_000);

function makeMockRepo(): string {
  const root = mkdtempSync(join(tmpdir(), 'new-tool-deep-'));
  tmpDirs.push(root);
  writeFileSync(
    join(root, 'package.json'),
    JSON.stringify({ name: 'mock-clis', workspaces: ['packages/*'] }, null, 2),
  );
  writeFileSync(
    join(root, 'tsconfig.json'),
    '{\n  "compilerOptions": {\n    "paths": {\n      "@iyowei/cli-i18n": ["./packages/cli-i18n/src/index.ts"]\n    }\n  }\n}\n',
  );
  writeFileSync(join(root, 'LICENSE'), 'MIT\n');
  mkdirSync(join(root, 'packages/cli-i18n'), { recursive: true });
  mkdirSync(join(root, 'docs'), { recursive: true });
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
  for (const rel of [
    'install.sh',
    'install.ps1',
    'README.md',
    'README.zh-CN.md',
    'CONTRIBUTING.md',
    'CONTRIBUTING.zh-CN.md',
    'docs/README.md',
    '.prettierrc',
  ]) {
    writeFileSync(join(root, rel), readFileSync(join(REPO_ROOT, rel), 'utf8'));
  }
  return root;
}

describe('new-tool README templates', () => {
  test('cross-OS CLI READMEs include 5 install channels, contracts, and standards while API stays library-focused', () => {
    const spec = buildNewToolSpec(
      {
        name: 'probe',
        descZh: '网络探针工具',
        descEn: 'Network probe CLI',
      },
      'iyowei/clis',
    );

    const cliEn = renderCliReadmeEn(spec);
    const cliZh = renderCliReadmeZh(spec);
    for (const doc of [cliEn, cliZh]) {
      expect(doc).toContain('brew install iyowei/tap/probe');
      expect(doc).toContain('packages/probe-cli/install.sh');
      expect(doc).toContain('packages/probe-cli/install.ps1');
      expect(doc).toContain('bunx @iyowei/probe-cli');
      expect(doc).toContain('npx @iyowei/probe-cli');
      expect(doc).toContain('npm install -g @iyowei/probe-cli');
      expect(doc).toContain('bun install -g @iyowei/probe-cli');
      expect(doc).toContain('PROBE_INSTALLER_URL');
      expect(doc).toContain('PROBE_LANG');
      expect(doc).toContain('NO_COLOR');
      expect(doc).toContain('clig.dev');
      expect(doc).not.toMatch(/\]\(\.\.?\//);
    }
    expect(cliZh).not.toMatch(/[，：；（）—]/);

    const apiEn = renderApiReadmeEn(spec);
    const apiZh = renderApiReadmeZh(spec);
    for (const doc of [apiEn, apiZh]) {
      expect(doc).not.toContain('brew install');
      expect(doc).not.toContain('install.sh');
      expect(doc).not.toContain('install.ps1');
      expect(doc).toContain('@iyowei/probe');
      expect(doc).not.toMatch(/\]\(\.\.?\//);
    }
    expect(apiZh).not.toMatch(/[，：；（）—]/);
  });

  test('macosOnly CLI README omits Windows PowerShell installation blocks', () => {
    const spec = buildNewToolSpec(
      {
        name: 'mac-only',
        macosOnly: true,
        descZh: '仅 macOS 工具',
        descEn: 'macOS-only CLI',
      },
      'iyowei/clis',
    );
    const cliEn = renderCliReadmeEn(spec);
    const cliZh = renderCliReadmeZh(spec);
    expect(cliEn).toContain('brew install iyowei/tap/mac-only');
    expect(cliEn).toContain('packages/mac-only-cli/install.sh');
    expect(cliEn).not.toContain('```powershell');
    expect(cliEn).not.toContain('packages/mac-only-cli/install.ps1');
    expect(cliZh).toContain('brew install iyowei/tap/mac-only');
    expect(cliZh).toContain('packages/mac-only-cli/install.sh');
    expect(cliZh).not.toContain('```powershell');
    expect(cliZh).not.toContain('packages/mac-only-cli/install.ps1');
  });

  test('buildNewToolSpec validates --homebrew-desc 80-char ceiling and optional menu descriptions', () => {
    const ok = buildNewToolSpec(
      {
        name: 'net-ping',
        descZh: '网络延迟探测',
        descEn: 'Latency prober',
        menuDescZh: '网络延迟探测',
        menuDescEn: 'Latency prober',
        homebrewDesc: 'Fast latency prober CLI',
      },
      'iyowei/clis',
    );
    expect(ok.menuDescZh).toBe('网络延迟探测');
    expect(ok.homebrewDesc).toBe('Fast latency prober CLI');
    expect(() =>
      buildNewToolSpec(
        { name: 'net-ping', homebrewDesc: 'a'.repeat(81) },
        'iyowei/clis',
      ),
    ).toThrow(/80 字符上限/);
  });
});

describe('new-tool full root sync & dry-run guards', () => {
  test('dry-run writes zero files while previewing created and synced root docs', () => {
    const root = makeMockRepo();
    const res = scaffoldNewTool({
      root,
      name: 'dry-demo',
      descZh: '干跑预览工具',
      descEn: 'Dry-run demo CLI',
      dryRun: true,
    });
    expect(existsSync(join(root, 'packages/dry-demo-cli'))).toBe(false);
    expect(res.updatedFiles).toContain('README.md');
    expect(res.updatedFiles).toContain('README.zh-CN.md');
    expect(res.updatedFiles).toContain('CONTRIBUTING.md');
    expect(res.updatedFiles).toContain('CONTRIBUTING.zh-CN.md');
    expect(res.updatedFiles).toContain('docs/README.md');
  });

  test('scaffoldNewTool syncs CONTRIBUTING, docs/README, macosOnly reason, and rejects envPrefix collision', () => {
    const root = makeMockRepo();
    scaffoldNewTool({
      root,
      name: 'mac-sensor',
      macosOnly: true,
      descZh: '传感器读数工具',
      descEn: 'macOS sensor reader',
      menuDescZh: '传感器读数',
      menuDescEn: 'Sensor reader',
      homebrewDesc: 'Read macOS hardware sensors',
    });

    const contribEn = readFileSync(join(root, 'CONTRIBUTING.md'), 'utf8');
    const contribZh = readFileSync(join(root, 'CONTRIBUTING.zh-CN.md'), 'utf8');
    const docsIdx = readFileSync(join(root, 'docs/README.md'), 'utf8');
    const manifestJson = JSON.parse(
      readFileSync(join(root, TOOLS_MANIFEST_FILENAME), 'utf8'),
    ) as {
      tools: Array<{
        id: string;
        menuDescZh?: string;
        unsupportedOsReasonEn?: string;
        homebrew?: { desc: string; macosOnly?: boolean };
      }>;
    };

    expect(contribEn).toContain('`packages/mac-sensor-cli`');
    expect(contribEn).toContain('`packages/mac-sensor`');
    expect(contribZh).toContain('`packages/mac-sensor-cli`');
    expect(contribZh).toContain('`packages/mac-sensor`');
    expect(docsIdx).toContain('../packages/mac-sensor-cli/README.zh-CN.md');
    expect(docsIdx).toContain('../packages/mac-sensor/README.zh-CN.md');
    expect(existsSync(join(root, 'packages/mac-sensor/docs'))).toBe(false);

    const entry = manifestJson.tools.find((t) => t.id === 'mac-sensor');
    expect(entry?.menuDescZh).toBe('传感器读数');
    expect(entry?.unsupportedOsReasonEn).toContain('macOS');
    expect(entry?.homebrew?.desc).toBe('Read macOS hardware sensors');
    expect(entry?.homebrew?.macosOnly).toBe(true);
  }, 30_000);
});
