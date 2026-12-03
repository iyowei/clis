/**
 * `scripts/new-tool.ts` 使用的极简合规双包/单包模板生成器。
 * 生成的包开箱即通过 `lint:deps`、`lint:cli`、`lint:tools`、启动器单源与双语 `--lang`/`--json` 契约。
 */

export interface NewToolSpec {
  id: string;
  bin: string;
  scope: string;
  single: boolean;
  macosOnly: boolean;
  descZh: string;
  descEn: string;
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
    message:
      locale === 'en'
        ? '${spec.id} is ready.'
        : '${spec.id} 已就绪。',
  };
}
`;
}

export function renderApiBuildTs(spec: NewToolSpec): string {
  return `/**
 * \`${spec.apiPackage}\` API 包构建脚本: 产出 \`dist/index.js\`、\`.d.ts\` 与 \`dist/manifest.json\`。
 */
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { cleanGitEnv } from '../../../scripts/lib/git-env.ts';

const ROOT = join(import.meta.dir, '..');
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

export function renderCliEntryTs(spec: NewToolSpec): string {
  const apiImport =
    spec.apiPackage !== undefined
      ? `import { run } from '${spec.apiPackage}';\n`
      : '';
  const runBody =
    spec.apiPackage !== undefined
      ? 'const result = run({ locale });'
      : `const result = { ok: true as const, message: locale === 'en' ? '${spec.id} is ready.' : '${spec.id} 已就绪。' };`;

  return `/**
 * \`${spec.cliPackage}\` CLI 入口薄壳 (原生双语 + AI Agent 确定性 JSON 契约 + 自更新/卸载)。
 */
import {
  type Locale,
  createCliI18n,
  formatExitAndDocsSection,
  handleLangCommand,
  preScanLang,
} from '@iyowei/cli-i18n';
import {
  UNINSTALL_VALUE_FLAGS,
  UPDATE_VALUE_FLAGS,
  handleUninstallCommand,
  handleUpdateCommand,
} from '@iyowei/cli-updater';
${apiImport}import pkg from '../package.json' with { type: 'json' };

const BIN = '${spec.bin}';
const i18n = createCliI18n({
  appName: '${spec.id}',
  envPrefix: '${spec.envPrefix}',
});

const UPDATER_OPTS = {
  packageName: '${spec.cliPackage}',
  binName: BIN,
  currentVersion: pkg.version,
  envPrefix: '${spec.envPrefix}',
  docsUrl: 'https://github.com/${spec.repo}/tree/main/${spec.cliDir}#readme',
};

function renderHelp(locale: Locale): string {
  const title =
    locale === 'en'
      ? \`\${BIN} v\${pkg.version} — ${spec.descEn}\`
      : \`\${BIN} v\${pkg.version} — ${spec.descZh}\`;
  const usage =
    locale === 'en'
      ? [
          'Usage:',
          \`  \${BIN} [options]\`,
          \`  \${BIN} <lang | update | uninstall> [options]\`,
          '',
          'Options:',
          '  --json              Emit machine-readable JSON output',
          '  --lang <zh|en>      Override output language',
          '  -V, --version       Print version',
          '  -h, --help          Show this help',
        ]
      : [
          '用法:',
          \`  \${BIN} [选项]\`,
          \`  \${BIN} <lang | update | uninstall> [选项]\`,
          '',
          '选项:',
          '  --json              输出稳定 JSON 结果',
          '  --lang <zh|en>      临时覆盖输出语言',
          '  -V, --version       输出版本号',
          '  -h, --help          显示此帮助',
        ];
  const exitSection = formatExitAndDocsSection({
    locale,
    rows: [
      {
        code: '0',
        desc: locale === 'en' ? 'Success' : '执行成功',
      },
      {
        code: '1',
        desc: locale === 'en' ? 'Invalid arguments or runtime error' : '参数或运行期错误',
      },
      {
        code: '130',
        desc: locale === 'en' ? 'Cancelled by user (Ctrl+C)' : '用户取消 (Ctrl+C)',
      },
    ],
    docsUrl: UPDATER_OPTS.docsUrl,
  });
  return \`\${title}\\n\\n\${usage.join('\\n')}\\n\\n\${exitSection}\\n\`;
}

export async function runCli(argv: readonly string[]): Promise<number> {
  const raw = [...argv];
  const sub = raw[0];
  const valueFlags =
    sub === 'update'
      ? UPDATE_VALUE_FLAGS
      : sub === 'uninstall'
        ? UNINSTALL_VALUE_FLAGS
        : undefined;
  const scanned = preScanLang(raw, { valueFlags });
  const locale = i18n.resolveLocale(scanned.cliLang);
  const args = scanned.rest;
  const json = args.includes('--json');

  if (args[0] === 'lang') {
    return handleLangCommand(args.slice(1), { i18n, locale, binName: BIN });
  }
  if (args[0] === 'update') {
    return handleUpdateCommand(args.slice(1), { ...UPDATER_OPTS, locale });
  }
  if (args[0] === 'uninstall') {
    return handleUninstallCommand(args.slice(1), { ...UPDATER_OPTS, locale });
  }
  if (args.includes('-h') || args.includes('--help')) {
    const help = renderHelp(locale);
    process.stdout.write(json ? \`\${JSON.stringify({ ok: true, help })}\\n\` : help);
    return 0;
  }
  if (args.includes('-V') || args.includes('--version')) {
    process.stdout.write(
      json
        ? \`\${JSON.stringify({ ok: true, version: pkg.version })}\\n\`
        : \`\${pkg.version}\\n\`,
    );
    return 0;
  }
  for (const arg of args) {
    if (arg !== '--json') {
      const message =
        locale === 'en' ? \`Unknown argument: \${arg}\` : \`未知参数: \${arg}\`;
      if (json) {
        process.stderr.write(
          \`\${JSON.stringify({ ok: false, error: { code: 'INVALID_ARGUMENT', message } })}\\n\`,
        );
      } else {
        process.stderr.write(\`\${message}\\n\`);
      }
      return 1;
    }
  }
  ${runBody}
  process.stdout.write(
    json ? \`\${JSON.stringify(result)}\\n\` : \`\${result.message}\\n\`,
  );
  return 0;
}

if (import.meta.main) {
  process.exitCode = await runCli(process.argv.slice(2));
}
`;
}

export function renderCliReleaseScripts(spec: NewToolSpec): {
  releaseArtifact: string;
  writeDistManifest: string;
  verifyRelease: string;
} {
  return {
    releaseArtifact: `import { join } from 'node:path';

import {
  type CliReleaseProfile,
  type DistManifest,
  type GitFacts,
  writeCliDistManifest,
} from '../../../scripts/lib/release-verify.ts';

export type { DistManifest, GitFacts };
export { writeCliDistManifest };

export const PACKAGE_ROOT = join(import.meta.dir, '..');
export const PROFILE: CliReleaseProfile = {
  packageName: '${spec.cliPackage}',
  binName: '${spec.bin}',
  distEntry: 'dist/cli.js',
  binEntry: 'bin/${spec.bin}.mjs',
};
`,
    writeDistManifest: `import { runWriteDistManifestCli } from '../../../scripts/lib/release-cli.ts';
import { PACKAGE_ROOT, PROFILE } from './release-artifact.ts';

if (import.meta.main) {
  process.exitCode = runWriteDistManifestCli(PACKAGE_ROOT, PROFILE);
}
`,
    verifyRelease: `import { runVerifyCliReleaseCli } from '../../../scripts/lib/release-cli.ts';
import { PACKAGE_ROOT, PROFILE } from './release-artifact.ts';

if (import.meta.main) {
  process.exitCode = runVerifyCliReleaseCli(PACKAGE_ROOT, PROFILE);
}
`,
  };
}
