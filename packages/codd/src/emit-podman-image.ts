/**
 * Podman 镜像引用、摘要钉死标签推导与工具容器包清单生成辅助 (内部模块, 不进入公开 `.d.ts`)。
 * 供 `emit-podman.ts` 调用: 统一处理标准 tag / `tag@sha256:` / 纯 `sha256:` 与 `@sha256:` 拼接,
 * 并为 `mongo-tools` 本地构建派生合法 OCI tag 与替换 `tools.package.json` / `tools.bun.lock` 包名。
 */
import { readTemplateFile } from './assets.ts';
import type { WorkloadType } from './formulas.ts';
import { type CoddLocale, loc } from './locale.ts';
import { TemplateRenderError } from './render.ts';

const TOOLS_LOCK_NAME_RE = /"name":\s*"codd"/;

interface ToolsPackageManifest {
  version: string;
  engines?: { bun?: string };
  dependencies: Record<string, string>;
  devDependencies: Record<string, string>;
}

/** 根据 imageTag 形态计算 `MONGO_IMAGE_NAME` 与 `MONGO_IMAGE_TAG` 之间的连接符 (`:` / `@` / `""`) */
export const resolveMongoImageSep = (imageTag: string): string => {
  if (imageTag.startsWith('@sha256:')) return '';
  if (imageTag.startsWith('sha256:')) return '@';
  return ':';
};

/**
 * 推导本地构建的 `mongo-tools` 实际 OCI 标签字面量 (单源供 compose / Makefile / `codd migrate` 共用):
 * - 纯 tag (无 sha256 摘要): 原样沿用 `imageTag`;
 * - 含 `@sha256:` 或 `sha256:` 摘要: 派生合法 OCI 本地 tag (`<tag>-<12hex>` 或 `sha256-<12hex>`, <= 128 字符)。
 */
export const resolveToolsImageTagLiteral = (imageTag: string): string => {
  const digestIdx = imageTag.indexOf('sha256:');
  if (digestIdx === -1) return imageTag;
  const hexStart = digestIdx + 'sha256:'.length;
  const shortHex = imageTag.slice(hexStart, hexStart + 12);
  const rawPrefix =
    imageTag.startsWith('@sha256:') || imageTag.startsWith('sha256:')
      ? 'sha256'
      : imageTag.slice(0, imageTag.indexOf('@sha256:')).slice(0, 115);
  return `${rawPrefix}-${shortHex}`;
};

/**
 * 推导本地构建的 `mongo-tools` 镜像标签表达式:
 * - 纯 tag (无 sha256 摘要): 沿用 `MONGO_IMAGE_TAG`;
 * - 含 `@sha256:` 或 `sha256:` 摘要: 派生合法 OCI 本地 tag (`<tag>-<12hex>` 或 `sha256-<12hex>`, <= 128 字符),
 *   避免 `podman build -t mongo-tools:...@sha256:...` 因摘要不可作为本地构建标签而报错。
 */
export const resolveToolsImageTagExpr = (
  imageTag: string,
): { composeTagExpr: string; makeTagExpr: string } => {
  if (!imageTag.includes('sha256:')) {
    return {
      composeTagExpr: '${MONGO_IMAGE_TAG}',
      makeTagExpr: '$(MONGO_IMAGE_TAG)',
    };
  }
  const safeTag = resolveToolsImageTagLiteral(imageTag);
  return {
    composeTagExpr: `\${TOOLS_IMAGE_TAG:-${safeTag}}`,
    makeTagExpr: `$(or $(TOOLS_IMAGE_TAG),${safeTag})`,
  };
};

export const formatBlockCompressorReason = (
  workload: WorkloadType,
  blockCompressor: 'zstd' | 'snappy',
  locale?: CoddLocale,
): string => {
  if (workload === 'write-heavy') {
    return loc(
      locale,
      'write-heavy 优先低开销 snappy 保障写入吞吐',
      'write-heavy prefers low-overhead snappy for write throughput',
    );
  }
  return blockCompressor === 'zstd'
    ? loc(
        locale,
        'CPU >= 2 核启用高压缩比 zstd',
        'CPU >= 2 cores enables high-ratio zstd',
      )
    : loc(locale, '单核低开销 snappy', 'single-core low-overhead snappy');
};

/** 读取并替换 `tools.package.json` 与 `tools.bun.lock` 中的包名为目标工具镜像名 */
export const buildToolsPackageFiles = (
  podmanTplDir: string,
  toolsImageName: string,
  locale?: CoddLocale,
): { toolsPkg: string; toolsLock: string } => {
  const baseToolsPkg = JSON.parse(
    readTemplateFile(podmanTplDir, 'tools.package.json'),
  ) as ToolsPackageManifest;
  const toolsPkg = `${JSON.stringify(
    {
      name: toolsImageName,
      version: baseToolsPkg.version,
      private: true,
      type: 'module',
      ...(baseToolsPkg.engines ? { engines: baseToolsPkg.engines } : {}),
      scripts: {
        backup: 'bun run backup.ts',
        restore: 'bun run restore.ts',
        drill: 'bun run drill.ts',
      },
      dependencies: baseToolsPkg.dependencies,
      devDependencies: baseToolsPkg.devDependencies,
    },
    null,
    2,
  )}\n`;

  const rawToolsLock = readTemplateFile(podmanTplDir, 'tools.bun.lock');
  if (!TOOLS_LOCK_NAME_RE.test(rawToolsLock)) {
    throw new TemplateRenderError(
      loc(
        locale,
        '模板 tools.bun.lock 缺少预期包名字段 "name": "codd", 无法替换为目标工具镜像名',
        'Template tools.bun.lock is missing expected "name": "codd" field; cannot substitute tools image name',
      ),
    );
  }
  const toolsLock = rawToolsLock.replace(
    TOOLS_LOCK_NAME_RE,
    `"name": "${toolsImageName}"`,
  );
  return { toolsPkg, toolsLock };
};
