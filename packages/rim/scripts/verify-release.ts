/**
 * 发布前置闸门 (`@iyowei/rim` API 包): 校验 git 干净态、产物清单、`d.ts` specifier 改写及 `npm pack` 白名单。
 */
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type PackFacts,
  type ReleaseFacts,
  type ReleaseVerdict,
  type VerifyProfile,
  judgeRelease as judgeReleaseCommon,
  normalizeCommit,
  readDistState,
  readGitText,
  readPackFiles,
  shortHash,
} from '../../../scripts/lib/release-verify.ts';

export const PACKAGE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '..',
);

export const PACK_FILES_EXPECTED: readonly string[] = [
  'CHANGELOG.md',
  'LICENSE',
  'README.md',
  'README.zh-CN.md',
  'package.json',
  'dist/baseline.d.ts',
  'dist/bridge-command.d.ts',
  'dist/bridge.d.ts',
  'dist/cdp.d.ts',
  'dist/chrome.d.ts',
  'dist/config-validate-sections.d.ts',
  'dist/config-validate.d.ts',
  'dist/config.d.ts',
  'dist/doctor.d.ts',
  'dist/errors.d.ts',
  'dist/feedback.d.ts',
  'dist/gate-options.d.ts',
  'dist/gate-pipeline.d.ts',
  'dist/gate.d.ts',
  'dist/git-commit.d.ts',
  'dist/html-report.d.ts',
  'dist/html-scan-linear.d.ts',
  'dist/html-scan.d.ts',
  'dist/http-body.d.ts',
  'dist/http-gate.d.ts',
  'dist/index.d.ts',
  'dist/index.js',
  'dist/lighthouse-diagnostics.d.ts',
  'dist/lighthouse-extract.d.ts',
  'dist/lighthouse-gate.d.ts',
  'dist/locale.d.ts',
  'dist/manifest.json',
  'dist/perf-stabilize.d.ts',
  'dist/probe-h2h3.d.ts',
  'dist/probe-load-adapters.d.ts',
  'dist/probe-load-builtin.d.ts',
  'dist/probe-load-h2.d.ts',
  'dist/probe-load.d.ts',
  'dist/probe-perf.d.ts',
  'dist/probe-proto-checks.d.ts',
  'dist/probe-proto-helpers.d.ts',
  'dist/probe-proto.d.ts',
  'dist/probe-quality-adapters.d.ts',
  'dist/probe-quality-axe.d.ts',
  'dist/probe-quality-link-eval.d.ts',
  'dist/probe-quality-links.d.ts',
  'dist/probe-quality.d.ts',
  'dist/probe-sec-csp.d.ts',
  'dist/probe-sec-testssl.d.ts',
  'dist/probe-sec-tls-eval.d.ts',
  'dist/probe-sec-tls.d.ts',
  'dist/probe-sec.d.ts',
  'dist/rules-filter.d.ts',
  'dist/rules.d.ts',
  'dist/runtime.d.ts',
  'dist/safe-fs.d.ts',
  'dist/security-ip.d.ts',
  'dist/security.d.ts',
  'dist/smoke-gate.d.ts',
  'dist/static-server.d.ts',
  'dist/types-config.d.ts',
  'dist/types.d.ts',
  'dist/verdict-lighthouse.d.ts',
  'dist/verdict.d.ts',
  'dist/waivers.d.ts',
];

const PROFILE: VerifyProfile = {
  entryFile: 'index.js',
  manifestFile: 'manifest.json',
  shaField: 'entrySha256',
  schemaVersion: 1,
  packExpected: PACK_FILES_EXPECTED,
};

export type VerifyFacts = ReleaseFacts & {
  dtsTsSpecifierHits: string[];
};

export type VerifyVerdict = ReleaseVerdict;

const DTS_TS_SPECIFIER_RE =
  /(?:from\s+['"]|import\s+['"]|import\(\s*['"])\.[^'"]+\.ts['"]/;

const dtsHits = (distDir: string): string[] => {
  const hits: string[] = [];
  const walk = (dir: string, prefix: string): void => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const rel = prefix === '' ? entry.name : `${prefix}/${entry.name}`;
      const abs = join(dir, entry.name);
      if (entry.isDirectory()) {
        walk(abs, rel);
      } else if (entry.isFile() && entry.name.endsWith('.d.ts')) {
        const text = readFileSync(abs, 'utf8');
        if (DTS_TS_SPECIFIER_RE.test(text)) hits.push(rel);
      }
    }
  };
  try {
    walk(distDir, '');
  } catch {
    // 产物缺失时由 judgeReleaseCommon 统一报出
  }
  return hits.sort();
};

export const collectFacts = (
  root: string,
  packOverride?: PackFacts,
): VerifyFacts => {
  const distDir = join(root, 'dist');
  return {
    gitStatus: readGitText(root, ['status', '--porcelain']),
    gitHead: normalizeCommit(readGitText(root, ['rev-parse', 'HEAD'])),
    dist: readDistState(distDir, PROFILE),
    dtsTsSpecifierHits: dtsHits(distDir),
    pack: packOverride ?? readPackFiles(root),
  };
};

export const judgeRelease = (facts: VerifyFacts): VerifyVerdict =>
  judgeReleaseCommon(facts, PROFILE, () =>
    facts.dtsTsSpecifierHits.length > 0
      ? `d.ts 残留 '.ts' specifier: ${facts.dtsTsSpecifierHits.join(', ')}; 检查 build 的 d.ts 后处理`
      : null,
  );

export interface ReleaseIo {
  out: (line: string) => void;
  err: (line: string) => void;
}

export const verifyRelease = (
  root: string,
  io: ReleaseIo,
  facts: VerifyFacts = collectFacts(root),
): number => {
  const verdict = judgeRelease(facts);
  if (verdict.ok) {
    io.out(
      `发布前置校验通过: 提交 ${shortHash(verdict.commit)} · 产物摘要 ${shortHash(verdict.sha256)}`,
    );
    return 0;
  }
  io.err(`发布前置校验未通过: ${verdict.reason}`);
  io.err(
    '  处置: 工作树干净后在包目录重新执行 bun run build, 并核对 PACK_FILES_EXPECTED。',
  );
  return 1;
};

const isDirectEntry =
  process.argv[1] !== undefined &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isDirectEntry) {
  process.exitCode = verifyRelease(PACKAGE_ROOT, {
    out: (line) => process.stdout.write(`${line}\n`),
    err: (line) => process.stderr.write(`${line}\n`),
  });
}
