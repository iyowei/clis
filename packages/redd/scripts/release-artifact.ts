/**
 * 发布自证闸门 (@iyowei/redd 纯编程 API + 模板资产包) 适配层。
 */
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type PackExpectation,
  readAssetPackExpectation,
} from '../../../scripts/lib/release-cli.ts';
import {
  type DistState,
  type ReleaseFacts,
  type ReleaseVerdict,
  type VerifyProfile,
  judgePackFiles as judgePackFilesCommon,
  judgeRelease as judgeReleaseCommon,
  readDistState as readDistStateCommon,
} from '../../../scripts/lib/release-verify.ts';

export const PACKAGE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '..',
);

export const ENTRY_FILE = 'index.js';
export const MANIFEST_FILE = 'manifest.json';
export const MANIFEST_SCHEMA_VERSION = 1;
export const ASSET_DIR = 'assets';
export const ASSET_TEMPLATE_DIR = 'template';
export const ASSET_MANIFEST_FILE = 'manifest.json';
export const ASSET_MANIFEST_SCHEMA_VERSION = 1;

export const NPM_UNSHIPPABLE_BASENAMES = new Set([
  '.gitignore',
  '.npmrc',
  '.dockerignore',
  '.helmignore',
  '.env.tmpl',
  '.env.secrets.tmpl',
]);

export const PACK_FILES_BASE: readonly string[] = [
  'LICENSE',
  'README.md',
  'README.zh-CN.md',
  'package.json',
  'dist/assets.d.ts',
  'dist/formulas.d.ts',
  'dist/generate.d.ts',
  'dist/index.d.ts',
  `dist/${ENTRY_FILE}`,
  `dist/${MANIFEST_FILE}`,
  'dist/locale.d.ts',
  'dist/render.d.ts',
  'dist/ssh.d.ts',
  'dist/state.d.ts',
  'dist/top-collector.d.ts',
  'dist/top-parser.d.ts',
  'dist/top-probe.d.ts',
  'dist/top-target.d.ts',
  'dist/top-types.d.ts',
  'dist/types.d.ts',
  'dist/validate.d.ts',
];

const PROFILE: VerifyProfile = {
  entryFile: ENTRY_FILE,
  manifestFile: MANIFEST_FILE,
  shaField: 'entrySha256',
  schemaVersion: MANIFEST_SCHEMA_VERSION,
  packExpected: [],
};

export type { PackExpectation };

export type VerifyFacts = ReleaseFacts & {
  dtsTsSpecifierHits: string[];
  dtsPrivateSpecifierHits?: string[];
};

const DTS_TS_FROM_RE = /from\s+['"]\.[^'"]+\.ts['"]/;
const DTS_TS_IMPORT_RE = /import\s+['"]\.[^'"]+\.ts['"]/;
const DTS_TS_DYNAMIC_RE = /import\(\s*['"]\.[^'"]+\.ts['"]\s*\)/;
const DTS_PRIVATE_PKG_RE =
  /['"]@iyowei\/(?:db-state|cli-i18n|cli-tty|cli-updater)(?:\/[^'"]*)?['"]/;

export const findDtsPrivateSpecifiers = (
  distDir: string,
  relPrefix = '',
): string[] => {
  const hits: string[] = [];
  try {
    for (const entry of readdirSync(distDir, { withFileTypes: true })) {
      const rel = relPrefix ? `${relPrefix}/${entry.name}` : entry.name;
      const abs = join(distDir, entry.name);
      if (entry.isDirectory()) {
        hits.push(...findDtsPrivateSpecifiers(abs, rel));
        continue;
      }
      if (!entry.isFile() || !entry.name.endsWith('.d.ts')) continue;
      const text = readFileSync(abs, 'utf8');
      const match = DTS_PRIVATE_PKG_RE.exec(text);
      if (match !== null) {
        hits.push(`${rel} -> ${match[0].slice(1, -1)}`);
      }
    }
  } catch {
    // dist 不在时由产物缺失分支统一报出
  }
  return hits.sort();
};

export const findDtsTsSpecifiers = (
  distDir: string,
  relPrefix = '',
): string[] => {
  const hits: string[] = [];
  try {
    for (const entry of readdirSync(distDir, { withFileTypes: true })) {
      const rel = relPrefix ? `${relPrefix}/${entry.name}` : entry.name;
      const abs = join(distDir, entry.name);
      if (entry.isDirectory()) {
        hits.push(...findDtsTsSpecifiers(abs, rel));
        continue;
      }
      if (!entry.isFile() || !entry.name.endsWith('.d.ts')) continue;
      const text = readFileSync(abs, 'utf8');
      if (
        DTS_TS_FROM_RE.test(text) ||
        DTS_TS_IMPORT_RE.test(text) ||
        DTS_TS_DYNAMIC_RE.test(text)
      ) {
        hits.push(rel);
      }
    }
  } catch {
    // dist 不在时由产物缺失分支统一报出
  }
  return hits.sort();
};

export const readPackExpectation = (root: string): PackExpectation =>
  readAssetPackExpectation(root, {
    baseFiles: PACK_FILES_BASE,
    assetDir: ASSET_DIR,
    templateDir: ASSET_TEMPLATE_DIR,
    manifestFile: ASSET_MANIFEST_FILE,
    schemaVersion: ASSET_MANIFEST_SCHEMA_VERSION,
    unshippableBasenames: [...NPM_UNSHIPPABLE_BASENAMES],
    rejectDotfiles: true,
  });

export {
  countDirtyEntries,
  normalizeCommit,
  parsePackFiles,
  previewDirtyEntries,
  readGitText,
  readPackFiles,
  sha256File,
  shortHash,
} from '../../../scripts/lib/release-verify.ts';
export type {
  DistState,
  PackFacts,
  ReleaseFacts,
  ReleaseVerdict,
} from '../../../scripts/lib/release-verify.ts';

export const readDistState = (distDir: string): DistState =>
  readDistStateCommon(distDir, PROFILE);

export const judgePackFiles = (
  files: string[],
  expected: readonly string[],
): { ok: true } | { ok: false; reason: string } =>
  judgePackFilesCommon(files, expected);

export const judgeRelease = (
  facts: VerifyFacts,
  expectation: PackExpectation,
): ReleaseVerdict =>
  judgeReleaseCommon(
    facts,
    { ...PROFILE, packExpected: expectation.files ?? [] },
    () => {
      if (facts.dtsTsSpecifierHits.length > 0) {
        return `d.ts 残留 '.ts' specifier: ${facts.dtsTsSpecifierHits.join(', ')}; 检查 build.ts 的 d.ts 后处理`;
      }
      if ((facts.dtsPrivateSpecifierHits?.length ?? 0) > 0) {
        return `d.ts 泄漏仓内私有共享库裸包名 (npm 下游会报 TS2307): ${facts.dtsPrivateSpecifierHits!.join(', ')}; 请在公开 types.ts 独立声明结构兼容接口`;
      }
      return expectation.issue;
    },
  );
