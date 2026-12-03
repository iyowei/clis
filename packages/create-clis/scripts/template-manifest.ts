/**
 * 骨架白名单登记表: 模板快照机制的唯一入模清单 (设计见 docs/designs/scaffold-template-snapshot.md)。
 *
 * 采用「纯白名单」口径: 仅声明新建零业务 clis 工程骨架所需的最小核心文件, 其余仓内业务产品、
 * 私有共享库、仓级运维脚本、历史 ADR 与 `.agents/` 技能均默认不入模, 无需登记排除条目。
 *
 * 三类入模处置:
 * - snapshot:   与项目名和领域无关的机制/配置文件, 原样进模板;
 * - generalize: 含原项目复合词汇形态的机制文件, 构建期替换为模板变量后进模板;
 * - reset:      槽位文件或含多产品本仓专属排除项的根配置, 改取 scripts/template-skeletons/ 干净骨架。
 */
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/** 仓库根 (packages/create-clis/scripts/ 上溯三级) */
export const REPO_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../../..',
);

/** 条目处置: 原样快照 / 泛化替换 / 重置为骨架 */
export type Disposition = 'snapshot' | 'generalize' | 'reset';

export interface ManifestEntry {
  /** 相对仓库根的路径; 目录条目以 `/` 收尾 */
  path: string;
  disposition: Disposition;
  /** 判定依据 (reset 必填) */
  note?: string;
}

const snap = (path: string): ManifestEntry => ({
  path,
  disposition: 'snapshot',
});
const gen = (path: string): ManifestEntry => ({
  path,
  disposition: 'generalize',
});
const rst = (path: string, note: string): ManifestEntry => ({
  path,
  disposition: 'reset',
  note,
});

export const TEMPLATE_MANIFEST: readonly ManifestEntry[] = [
  // snapshot: 纯通用机制与配置, 原样进模板
  ...[
    '.editorconfig',
    '.gitattributes',
    '.npmrc',
    '.nvmrc',
    '.prettierrc',
    '.releaserc.json',
    'lefthook.yml',
    '.github/workflows/ci.yml',
    '.github/workflows/release.yml',
    '.vscode/extensions.json',
    '.vscode/settings.json',
    '.vscode/tasks.json',
    'scripts/ci.ts',
    'scripts/ci-remote.ts',
    'scripts/ci-remote.test.ts',
    'scripts/install-git-hooks.mjs',
    'scripts/safe-install.ts',
    'scripts/smoke-install.ts',
    'scripts/smoke-install.test.ts',
    'scripts/lib/ci-env.ts',
    'scripts/lib/ci-remote-core.ts',
    'scripts/lib/git-env.ts',
    'scripts/lib/launcher-mjs-template.ts',
    'scripts/lib/launcher-template.ts',
    'scripts/lib/lint-cross-platform-hooks.ts',
    'scripts/lib/npm-trust-parse.ts',
    'scripts/lib/release-cli.ts',
    'scripts/lib/release-verify.ts',
    'scripts/lib/smoke-install-paths.ts',
    'scripts/lib/tmp-root.ts',
    'scripts/lib/workspace.ts',
    'scripts/lib/workspace.test.ts',
    'scripts/lint-cli-contracts.ts',
    'scripts/lint-cross-platform.ts',
    'scripts/lint-cross-platform.test.ts',
    'scripts/lint-lockfile.ts',
    'scripts/lint-lockfile.test.ts',
    'scripts/lint-dependency-direction.ts',
    'scripts/lint-dependency-direction.test.ts',
    'scripts/lint-stray-backups.ts',
    'scripts/lint-stray-backups.test.ts',
    'docs/conformance/README.md',
    'docs/conformance/adversarial-reviewer.md',
    'docs/conformance/common-discipline.md',
    'docs/conformance/target-rust.md',
    'docs/conformance/ts-porting-pitfalls.md',
    'scripts/conformance/api-harness.ts',
    'scripts/conformance/command-argv.ts',
    'scripts/conformance/compare.ts',
    'scripts/conformance/compare.test.ts',
    'scripts/conformance/fixture.ts',
    'scripts/conformance/fuzz-generators.ts',
    'scripts/conformance/fuzz-invariants.ts',
    'scripts/conformance/make-mutants.ts',
    'scripts/conformance/protocol-discovery.ts',
    'scripts/conformance/report.ts',
    'scripts/conformance/report.test.ts',
    'scripts/conformance/run-diff-fuzz.ts',
    'scripts/conformance/run-diff-fuzz.test.ts',
    'scripts/conformance/validate.ts',
    'scripts/conformance/validate-coverage.ts',
    'scripts/conformance/validate-coverage.test.ts',
    'packages/sweep/scripts/verify-release.test.ts',
    'packages/sweep-cli/tsconfig.json',
    'packages/sweep-cli/bin/bunfig.toml',
    'packages/sweep-cli/scripts/release.fixtures.ts',
    'packages/sweep-cli/scripts/write-dist-manifest.test.ts',
  ].map(snap),

  // generalize: 替换原项目复合词汇后进模板
  ...[
    'CODE_OF_CONDUCT.md',
    'LICENSE',
    'scripts/install-git-hooks.test.ts',
    'scripts/lint-doc-examples.ts',
    'scripts/lint-doc-examples.test.ts',
    'scripts/lint-doc-references.ts',
    'scripts/lint-doc-references.test.ts',
    'scripts/npm-trust-guard.ts',
    'scripts/npm-trust-guard.test.ts',
    'scripts/conformance/corpus.ts',
    'scripts/conformance/run-conformance.ts',
    'packages/sweep/LICENSE',
    'packages/sweep-cli/LICENSE',
    'packages/sweep-cli/bin/sweep',
    'packages/sweep-cli/bin/sweep.cmd',
    'packages/sweep-cli/bin/sweep.d.mts',
    'packages/sweep-cli/bin/sweep.mjs',
    'packages/sweep-cli/scripts/release-artifact.ts',
    'packages/sweep-cli/scripts/verify-release.ts',
    'packages/sweep-cli/scripts/verify-release.test.ts',
    'packages/sweep-cli/scripts/write-dist-manifest.ts',
  ].map(gen),

  // reset: 换用干净的模板化骨架 (隔离本仓私有包路径、镜像源与领域文案)
  rst(
    '.oxlintrc.json',
    '根配置含本仓私有包 (create-clis/codd/codd-cli) 排除项; 换干净骨架防泄漏',
  ),
  rst('.prettierignore', '根配置含本仓私有包与模板排除项; 换干净骨架防泄漏'),
  rst('tsconfig.json', '根配置含多产品 paths 与私有包排除; 换干净双包骨架'),
  rst('bunfig.toml', '根配置含本仓私有包测试排除项; 换干净官方源骨架'),
  rst('turbo.jsonc', '根配置含本仓注释与 bench 任务; 换干净通用 turbo 骨架'),
  rst(
    '.gitignore',
    '根 .gitignore 含本仓私有包与 bench/mutants 路径; 换干净通用骨架',
  ),
  rst(
    '.gitignorerc.json',
    '根 .gitignorerc.json 含本仓私有包路径; 换干净通用骨架',
  ),
  rst(
    'scripts/lint-doc-shared.ts',
    '根脚本 SKIP_PATHS 含本仓私有包模板路径; 换空 SKIP_PATHS 干净骨架',
  ),
  rst(
    '.github/PULL_REQUEST_TEMPLATE.md',
    '根 PR 模板含 sweep 专属文案; 换通用骨架',
  ),
  rst('.vscode/launch.json', '根配置列全仓多产品调试项; 换新项目双包调试骨架'),
  rst(
    '.github/ISSUE_TEMPLATE/bug_report.yml',
    '根模板列出本仓全量包清单; 换新项目双包缺陷报告骨架',
  ),
  rst(
    '.github/ISSUE_TEMPLATE/feature_request.yml',
    '根模板列出本仓全量包清单; 换新项目双包需求建议骨架',
  ),
  rst(
    'package.json',
    '根 package.json 换新项目骨架 (与本仓根 devDependencies 保持单测强制同步)',
  ),
  rst('CONTRIBUTING.md', '换通用贡献指南骨架'),
  rst('CONTRIBUTING.zh-CN.md', '换通用贡献指南中文骨架'),
  rst('README.md', '换模板化根 README 骨架'),
  rst('README.zh-CN.md', '换模板化根 README 中文骨架'),
  rst('AGENTS.md', '换模板化 AI 导航骨架'),
  rst('SECURITY.md', '换通用安全策略骨架'),
  rst('docs/README.md', '换两级文档骨架总索引'),
  rst('docs/development.md', '换通用开发指南骨架'),
  rst('docs/designs/README.md', '换空组设计索引骨架'),
  rst('docs/designs/tech-debt.md', '换空技术债登记册骨架 (标准档装备)'),
  rst('docs/adrs/README.md', '换空 ADR 索引骨架 (新项目从 0001 起)'),
  rst(
    'packages/sweep/package.json',
    '换中性示例 API 包清单骨架 (version 0.0.0)',
  ),
  rst(
    'packages/sweep/tsconfig.json',
    '换只含 src 与 scripts 的示例包 tsconfig 骨架 (隔离本仓 bench)',
  ),
  rst(
    'packages/sweep/tsconfig.build.json',
    '本仓 API 包排除 sweep 内部模块 (fixtures/runtime/scan-*); 换干净中性排除表骨架',
  ),
  rst(
    'packages/sweep/scripts/build.ts',
    '本仓 API 包构建脚本含 sweep 专属 INTERNAL_DTS_FILES 清理表; 换空清理表干净骨架并补 bun x --no-install',
  ),
  rst('packages/sweep/README.md', '换最小示例 API 包 README 骨架'),
  rst('packages/sweep/README.zh-CN.md', '换最小示例 API 包中文 README 骨架'),
  rst('packages/sweep/CHANGELOG.md', '换占位 CHANGELOG 骨架'),
  rst('packages/sweep/src/', '换最小 greet 示例源码骨架'),
  rst(
    'packages/sweep/docs/protocol/',
    '换最小 greet 增强档协议与语料骨架, 使 --tier full 端到端全绿',
  ),
  rst('packages/sweep/scripts/verify-release.ts', '换示例 API 包发布自证骨架'),
  rst(
    'packages/sweep-cli/package.json',
    '换中性示例 CLI 包清单骨架 (version 0.0.0)',
  ),
  rst('packages/sweep-cli/README.md', '换最小示例 CLI 包 README 骨架'),
  rst(
    'packages/sweep-cli/README.zh-CN.md',
    '换最小示例 CLI 包中文 README 骨架',
  ),
  rst('packages/sweep-cli/CHANGELOG.md', '换占位 CHANGELOG 骨架'),
  rst(
    'packages/sweep-cli/src/',
    '换最小 greet CLI 薄壳与通用启动器自证单测骨架',
  ),
];
