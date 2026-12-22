/**
 * `scripts/new-tool.ts` 的 TypeScript API / CLI 文件清单构造助手。
 */
import {
  type NewToolSpec,
  renderApiBuildTs,
  renderApiIndexTs,
  renderApiPackageJson,
  renderApiReadmeEn,
  renderApiReadmeZh,
  renderApiTestTs,
  renderCliEntryTs,
  renderCliPackageJson,
  renderCliReadmeEn,
  renderCliReadmeZh,
  renderCliReleaseScripts,
  renderCliTestTs,
} from './new-tool-templates.ts';

export function buildTsApiFiles(
  spec: NewToolSpec,
  licenseText: string,
): Array<readonly [string, string]> {
  if (spec.apiDir === undefined || spec.apiPackage === undefined) return [];
  const d = spec.apiDir;
  return [
    [`${d}/package.json`, renderApiPackageJson(spec)],
    [
      `${d}/tsconfig.json`,
      '{\n  "extends": "../../tsconfig.json",\n  "compilerOptions": { "types": ["bun-types", "node"] },\n  "include": ["src", "scripts"]\n}\n',
    ],
    [
      `${d}/tsconfig.build.json`,
      '{\n  "extends": "../../tsconfig.json",\n  "compilerOptions": {\n    "types": ["node"],\n    "noEmit": false,\n    "emitDeclarationOnly": true,\n    "declaration": true,\n    "rootDir": "src",\n    "outDir": "dist"\n  },\n  "include": ["src/**/*.ts"],\n  "exclude": ["src/**/*.test.ts", "scripts"]\n}\n',
    ],
    [`${d}/src/index.ts`, renderApiIndexTs(spec)],
    [`${d}/src/index.test.ts`, renderApiTestTs(spec)],
    [`${d}/scripts/build.ts`, renderApiBuildTs(spec)],
    [
      `${d}/scripts/verify-release.ts`,
      [
        "import { existsSync } from 'node:fs';",
        "import { dirname, join, resolve } from 'node:path';",
        "import { fileURLToPath } from 'node:url';",
        '',
        "const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');",
        'if (',
        "  !existsSync(join(root, 'dist/index.js')) ||",
        "  !existsSync(join(root, 'dist/index.d.ts'))",
        ') {',
        "  process.stderr.write('Missing dist build outputs\\n');",
        '  process.exit(1);',
        '}',
        '',
      ].join('\n'),
    ],
    [`${d}/README.md`, renderApiReadmeEn(spec)],
    [`${d}/README.zh-CN.md`, renderApiReadmeZh(spec)],
    [`${d}/CHANGELOG.md`, '# Changelog\n'],
    [`${d}/LICENSE`, licenseText],
  ];
}

export function buildTsCliFiles(
  spec: NewToolSpec,
  sharedVersions: Readonly<{ i18n: string; updater: string }>,
  licenseText: string,
): Array<readonly [string, string]> {
  const d = spec.cliDir;
  const relScripts = renderCliReleaseScripts(spec);
  return [
    [`${d}/package.json`, renderCliPackageJson(spec, sharedVersions)],
    [
      `${d}/tsconfig.json`,
      '{\n  "extends": "../../tsconfig.json",\n  "compilerOptions": { "types": ["bun-types", "node"] },\n  "include": ["src", "scripts", "bin"]\n}\n',
    ],
    [`${d}/src/cli.ts`, renderCliEntryTs(spec)],
    [`${d}/src/cli.test.ts`, renderCliTestTs(spec)],
    [`${d}/scripts/release-artifact.ts`, relScripts.releaseArtifact],
    [`${d}/scripts/write-dist-manifest.ts`, relScripts.writeDistManifest],
    [`${d}/scripts/verify-release.ts`, relScripts.verifyRelease],
    [`${d}/README.md`, renderCliReadmeEn(spec)],
    [`${d}/README.zh-CN.md`, renderCliReadmeZh(spec)],
    [`${d}/CHANGELOG.md`, '# Changelog\n'],
    [`${d}/LICENSE`, licenseText],
  ];
}
