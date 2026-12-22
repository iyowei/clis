/**
 * `scripts/new-tool.ts` 使用的极简合规双包/单包模板生成器。
 * 生成的包开箱即通过 `lint:deps`、`lint:cli`、`lint:tools`、启动器单源与双语 `--lang`/`--json` 契约,
 * 且源码与构建/发布脚本不依赖 Bun 专属 `import.meta.dir`/`import.meta.main`, 兼容 Node/Bun 双运行时。
 */

export { renderCliEntryTs } from './new-tool-cli-template.ts';
export {
  renderApiReadmeEn,
  renderApiReadmeZh,
  renderCliReadmeEn,
  renderCliReadmeZh,
} from './new-tool-readme-template.ts';

export type ToolLang = 'ts' | 'rust';

export interface NewToolSpec {
  id: string;
  bin: string;
  lang: ToolLang;
  scope: string;
  single: boolean;
  macosOnly: boolean;
  descZh: string;
  descEn: string;
  menuDescZh?: string;
  menuDescEn?: string;
  homebrewDesc?: string;
  envPrefix: string;
  repo: string;
  apiDir?: string;
  cliDir: string;
  apiPackage?: string;
  cliPackage: string;
}

/** 生成 API 包 `package.json` */
export function renderApiPackageJson(spec: NewToolSpec): string {
  const pkg = {
    name: spec.apiPackage,
    version: '0.1.0',
    private: true,
    description: `${spec.descEn}. ${spec.descZh}。`,
    homepage: `https://github.com/${spec.repo}/tree/main/${spec.apiDir}#readme`,
    repository: {
      type: 'git',
      url: `git+https://github.com/${spec.repo}.git`,
      directory: spec.apiDir,
    },
    bugs: { url: `https://github.com/${spec.repo}/issues` },
    license: 'MIT',
    author: 'iTonyYo (https://github.com/iTonyYo)',
    type: 'module',
    sideEffects: false,
    ...(spec.macosOnly ? { os: ['darwin'] } : {}),
    main: './dist/index.js',
    types: './dist/index.d.ts',
    exports: {
      '.': { types: './dist/index.d.ts', default: './dist/index.js' },
    },
    files: [
      'dist/index.js',
      'dist/**/*.d.ts',
      'dist/manifest.json',
      'README.md',
      'README.zh-CN.md',
      'LICENSE',
      'CHANGELOG.md',
    ],
    engines: { node: '>=22.18.0' },
    publishConfig: {
      access: 'public',
      registry: 'https://registry.npmjs.org/',
    },
    scripts: {
      build: 'bun scripts/build.ts',
      prepublishOnly: 'npm run build && npm run verify:release',
      'verify:release': 'bun scripts/verify-release.ts',
      typecheck: 'bun check',
      test: 'bun test',
    },
  };
  return `${JSON.stringify(pkg, null, 2)}\n`;
}

/** 生成 CLI 包 `package.json` */
export function renderCliPackageJson(
  spec: NewToolSpec,
  sharedVersions: Readonly<{ i18n: string; updater: string }>,
): string {
  const devDeps: Record<string, string> = {
    '@iyowei/cli-i18n': sharedVersions.i18n,
    '@iyowei/cli-updater': sharedVersions.updater,
    ...(spec.apiPackage !== undefined ? { [spec.apiPackage]: '0.1.0' } : {}),
  };
  const pkg = {
    name: spec.cliPackage,
    version: '0.1.0',
    private: true,
    description: `${spec.descEn}. ${spec.descZh}。`,
    homepage: `https://github.com/${spec.repo}/tree/main/${spec.cliDir}#readme`,
    repository: {
      type: 'git',
      url: `git+https://github.com/${spec.repo}.git`,
      directory: spec.cliDir,
    },
    bugs: { url: `https://github.com/${spec.repo}/issues` },
    license: 'MIT',
    author: 'iTonyYo (https://github.com/iTonyYo)',
    type: 'module',
    ...(spec.macosOnly ? { os: ['darwin'] } : {}),
    bin: { [spec.bin]: `bin/${spec.bin}.mjs` },
    files: [`bin/${spec.bin}.mjs`, 'bin/bunfig.toml', 'dist'],
    engines: { node: '>=22.18.0' },
    publishConfig: {
      access: 'public',
      registry: 'https://registry.npmjs.org/',
    },
    devDependencies: devDeps,
    scripts: {
      build:
        'bun build src/cli.ts --target=node --minify-whitespace --minify-syntax --outfile=dist/cli.js && bun scripts/write-dist-manifest.ts',
      prepublishOnly: 'npm run build && npm run verify:release',
      'verify:release': 'bun scripts/verify-release.ts',
      typecheck: 'bun check',
      test: 'bun test --preload ../cli-i18n/test-preload.ts',
    },
  };
  return `${JSON.stringify(pkg, null, 2)}\n`;
}

export function renderApiIndexTs(spec: NewToolSpec): string {
  return `/**
 * \`${spec.apiPackage}\` 可编程 API 入口 (零运行期外部依赖, 原生双语 locale 传递)。
 */

export type Locale = 'zh' | 'en';

export interface RunOptions {
  /** 输出语言 (默认 zh) */
  locale?: Locale;
}

export interface RunResult {
  ok: true;
  message: string;
}

/** 示例主函数: 替换为真实领域逻辑 */
export function run(options: RunOptions = {}): RunResult {
  const locale: Locale = options.locale === 'en' ? 'en' : 'zh';
  return {
    ok: true,
    message: locale === 'en' ? '${spec.id} is ready.' : '${spec.id} 已就绪。',
  };
}
`;
}

export function renderApiTestTs(spec: NewToolSpec): string {
  return `/**
 * \`${spec.apiPackage}\` 基础双语 API 回归单测。
 */
import { describe, expect, test } from 'bun:test';

import { run } from './index.ts';

describe('${spec.apiPackage}', () => {
  test('支持中英双语返回确定性结果', () => {
    expect(run()).toEqual({ ok: true, message: '${spec.id} 已就绪。' });
    expect(run({ locale: 'en' })).toEqual({
      ok: true,
      message: '${spec.id} is ready.',
    });
  });
});
`;
}

export function renderCliTestTs(spec: NewToolSpec): string {
  return `/**
 * \`${spec.cliPackage}\` 基础 CLI 入口与双语 JSON 契约单测。
 */
import { describe, expect, test } from 'bun:test';

import { runCli } from './cli.ts';

describe('${spec.cliPackage}', () => {
  test('--version 与非法参数返回正确退出码', async () => {
    expect(await runCli(['--version', '--json'])).toBe(0);
    expect(await runCli(['--unknown-flag', '--json'])).toBe(1);
    expect(await runCli(['--', '--version'])).toBe(1);
  });
});
`;
}

export function renderApiBuildTs(spec: NewToolSpec): string {
  return `/**
 * \`${spec.apiPackage}\` API 包构建脚本: 产出 \`dist/index.js\`、\`.d.ts\` 与 \`dist/manifest.json\`。
 */
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { cleanGitEnv } from '../../../scripts/lib/git-env.ts';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const DIST = join(ROOT, 'dist');

function collectDtsFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const abs = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...collectDtsFiles(abs));
    else if (entry.isFile() && entry.name.endsWith('.d.ts')) out.push(abs);
  }
  return out;
}

rmSync(DIST, { recursive: true, force: true });

const bundle = spawnSync(
  'bun',
  [
    'build',
    join(ROOT, 'src/index.ts'),
    '--target=node',
    \`--outfile=\${join(DIST, 'index.js')}\`,
  ],
  { stdio: 'inherit' },
);
if (bundle.status !== 0) process.exit(bundle.status ?? 1);

const types = spawnSync(
  'bun',
  ['x', '--no-install', 'tsc', '-p', join(ROOT, 'tsconfig.build.json')],
  { stdio: 'inherit' },
);
if (types.status !== 0) process.exit(types.status ?? 1);

for (const path of collectDtsFiles(DIST)) {
  const before = readFileSync(path, 'utf8');
  const after = before
    .replace(/(from\\s+['"])(\\.[^'"]+)\\.ts(['"])/g, '$1$2.js$3')
    .replace(/(import\\s+['"])(\\.[^'"]+)\\.ts(['"])/g, '$1$2.js$3')
    .replace(/(import\\(\\s*['"])(\\.[^'"]+)\\.ts(['"]\\s*\\))/g, '$1$2.js$3');
  if (after !== before) writeFileSync(path, after);
}

const gitText = (args: string[]): string | null => {
  const res = spawnSync('git', args, {
    cwd: ROOT,
    encoding: 'utf8',
    env: cleanGitEnv(),
  });
  return res.status === 0 ? res.stdout.trim() : null;
};

const head = gitText(['rev-parse', 'HEAD']);
const status = gitText(['status', '--porcelain']);
writeFileSync(
  join(DIST, 'manifest.json'),
  \`\${JSON.stringify(
    {
      schemaVersion: 1,
      entry: 'index.js',
      entrySha256: createHash('sha256')
        .update(readFileSync(join(DIST, 'index.js')))
        .digest('hex'),
      commit: head,
      dirty: status === null ? null : status.length > 0,
      builtAt: new Date().toISOString(),
    },
    null,
    2,
  )}\\n\`,
);
`;
}

export function renderCliReleaseScripts(spec: NewToolSpec): {
  releaseArtifact: string;
  writeDistManifest: string;
  verifyRelease: string;
} {
  return {
    releaseArtifact: `/**
 * 发布产物身份契约与校验配置 (\`${spec.cliPackage}\`)。
 */
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type CliDistManifest,
  type GitFacts,
  writeCliDistManifest,
} from '../../../scripts/lib/release-cli.ts';
import type { VerifyProfile } from '../../../scripts/lib/release-verify.ts';

export type DistManifest = CliDistManifest;
export type { GitFacts };
export { writeCliDistManifest };

export const PACKAGE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '..',
);
export const PACK_FILES_EXPECTED: readonly string[] = [
  'LICENSE',
  'README.md',
  'README.zh-CN.md',
  'bin/${spec.bin}.mjs',
  'bin/bunfig.toml',
  'dist/cli.js',
  'dist/manifest.json',
  'package.json',
];
export const PROFILE: VerifyProfile = {
  entryFile: 'cli.js',
  manifestFile: 'manifest.json',
  shaField: 'cliSha256',
  schemaVersion: 1,
  packExpected: PACK_FILES_EXPECTED,
};
`,
    writeDistManifest: `/**
 * 构建后产物清单写入入口 (\`${spec.cliPackage}\`): 生成 \`dist/manifest.json\`。
 */
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { runWriteDistManifestCli } from '../../../scripts/lib/release-cli.ts';
import { PACKAGE_ROOT, PROFILE } from './release-artifact.ts';

const isDirectEntry =
  process.argv[1] !== undefined &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isDirectEntry) {
  process.exitCode = runWriteDistManifestCli(PACKAGE_ROOT, PROFILE);
}
`,
    verifyRelease: `/**
 * 发布前自证闸门入口 (\`${spec.cliPackage}\`): 校验 git 干净态、\`dist/cli.js\` SHA-256 与 \`npm pack\` 白名单。
 */
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { runVerifyReleaseCli } from '../../../scripts/lib/release-cli.ts';
import { PACKAGE_ROOT, PROFILE } from './release-artifact.ts';

const isDirectEntry =
  process.argv[1] !== undefined &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isDirectEntry) {
  process.exitCode = runVerifyReleaseCli(PACKAGE_ROOT, PROFILE);
}
`,
  };
}
