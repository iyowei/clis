/**
 * `codd init` 模板与 Schema 导出逻辑 (§4.4.4):
 * 默认导出到当前目录 (契合 infra Git 仓库工作流; 传 `--global-only` 时导出至全局数据目录):
 * - `deploy.schema.json` (保持 `$schema` 引用兼容)
 * - `mongodb-2c2g.example.json` (`.example.json` 后缀避免干扰无参 `./mongodb-*.json` 自动探测)
 * - `.gitignore` 仅忽略 `dist/` 与 `.env.secrets`, 鼓励将无敏清单与 `*.lock.json` 纳入 Git 版本控制。
 */
import {
  closeSync,
  lstatSync,
  mkdirSync,
  openSync,
  writeFileSync,
} from 'node:fs';
import { join } from 'node:path';

import { type Locale } from '@iyowei/cli-i18n';
import {
  ConfigError,
  copyTemplateFile,
  resolveTemplateRoot,
} from '@iyowei/codd';

import { ct, getCoddLocale } from './i18n.ts';
import { printAlert, printHeader } from './ui/index.ts';
import { assertSafeManifestSavePath } from './wizard-save.ts';
import type { WorkspaceScope } from './workspace.ts';

export interface InitExportResult {
  scope: WorkspaceScope;
  workDir: string;
  schemaFile: string;
  sampleFile: string;
  sampleCreated: boolean;
  gitignoreFile: string;
  gitignoreCreated: boolean;
}

export const exportSchemaAndSample = (
  workDir: string,
  entryMetaUrl: string,
  json = false,
  locale: Locale = getCoddLocale(),
  scope: WorkspaceScope = 'local',
): InitExportResult => {
  assertSafeManifestSavePath(workDir, 'deploy.schema.json');
  mkdirSync(workDir, { recursive: true });
  const schemaTplDir = join(
    resolveTemplateRoot(undefined, entryMetaUrl, locale),
    'schema',
  );
  const assertInitTargetNotSymlink = (targetPath: string): boolean => {
    try {
      const st = lstatSync(targetPath);
      if (st.isSymbolicLink() || !st.isFile()) {
        throw new ConfigError(
          locale === 'en'
            ? `Refused to write symlink or non-regular file: ${targetPath}`
            : `拒绝写入符号链接或非普通文件: ${targetPath}`,
        );
      }
      return true;
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code === 'ENOENT') return false;
      throw err;
    }
  };
  const dstSchema = join(workDir, 'deploy.schema.json');
  const dstSample = join(workDir, 'mongodb-2c2g.example.json');
  copyTemplateFile(schemaTplDir, 'deploy.schema.json', dstSchema, locale);
  let sampleCreated = false;
  if (!assertInitTargetNotSymlink(dstSample)) {
    copyTemplateFile(
      schemaTplDir,
      'mongodb-2c2g.example.json',
      dstSample,
      locale,
    );
    sampleCreated = true;
  }

  const gitignorePath = join(workDir, '.gitignore');
  let gitignoreCreated = false;
  if (!assertInitTargetNotSymlink(gitignorePath)) {
    let fd: number | null = null;
    try {
      fd = openSync(gitignorePath, 'wx', 0o644);
      writeFileSync(fd, 'dist/\n.env.secrets\n', 'utf8');
      gitignoreCreated = true;
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code !== 'EEXIST') throw err;
    } finally {
      if (fd !== null) closeSync(fd);
    }
  }

  const result: InitExportResult = {
    scope,
    workDir,
    schemaFile: dstSchema,
    sampleFile: dstSample,
    sampleCreated,
    gitignoreFile: gitignorePath,
    gitignoreCreated,
  };
  if (json) {
    process.stdout.write(
      `${JSON.stringify({ ok: true, ...result }, null, 2)}\n`,
    );
    return result;
  }

  printHeader(
    ct('配置模板已导出', 'Starter Templates Exported'),
    scope === 'global-only'
      ? ct(
          `已在全局数据目录 (${workDir}) 准备 JSON Schema 与 2C2G 参考清单。`,
          `Prepared JSON Schema and 2C2G starter manifest in global data directory (${workDir}).`,
        )
      : ct(
          '已在当前目录准备 JSON Schema 与 2C2G 参考清单 (无敏清单与 *.lock.json 可直接提交 Git)。',
          'Prepared JSON Schema and 2C2G starter manifest in the current directory (non-sensitive manifests & *.lock.json are Git-safe).',
        ),
  );
  console.log('');
  printAlert('ok', ct(`已写入 ${dstSchema}`, `Wrote ${dstSchema}`));
  if (sampleCreated) {
    printAlert(
      'ok',
      ct(
        `已创建参考配置 ${dstSample} (可复制为 mongodb-shared.json 后直接运行 codd)`,
        `Created starter manifest ${dstSample} (copy to mongodb-shared.json and run 'codd')`,
      ),
    );
  } else {
    printAlert(
      'warn',
      ct(
        `${dstSample} 已存在, 已跳过覆盖`,
        `${dstSample} already exists; skipped`,
      ),
    );
  }
  if (gitignoreCreated) {
    printAlert(
      'ok',
      ct(
        `已创建 ${gitignorePath} (仅忽略 dist/ 与 .env.secrets; 放行无敏清单与 *.lock.json)`,
        `Created ${gitignorePath} (ignores dist/ and .env.secrets only; manifests & *.lock.json are Git-safe)`,
      ),
    );
  } else {
    printAlert(
      'warn',
      ct(
        `${gitignorePath} 已存在, 已跳过写入 (请确认已忽略 dist/ 与 .env.secrets)`,
        `${gitignorePath} already exists; verify dist/ and .env.secrets are ignored`,
      ),
    );
  }
  console.log('');
  return result;
};
