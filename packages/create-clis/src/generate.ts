/**
 * 项目生成主流程: 目标校验 -> 复制快照 -> 载体还原 -> 按档裁剪 -> 代入变量 -> 格式化收口 -> 二道自检 -> 收尾 hooks。
 *
 * 上游由 `cli.ts` 调用, 下游串联 `template-snapshot.ts` / `tier.ts` / `render.ts` 与跨平台子进程收尾。
 * 关键约束: 目标已存在且非空抛 `TargetRejectedError` (未写入, 不得谎报半成品); 写入后失败保留半成品;
 * 紧贴 `cpSync` 还原 `_gitignore`/`_npmrc` 载体名 (避开 npm 打包机制剔除); 用生成器自带 prettier 收口,
 * 且二道自检先于 git init / bun install, 避免坏产物被收尾动作固化。
 */
import {
  chmodSync,
  cpSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  rmdirSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { createRequire } from 'node:module';
import { availableParallelism } from 'node:os';
import { dirname, join, posix, resolve, win32 } from 'node:path';

import type { Locale } from '@iyowei/cli-i18n';
import type * as Prettier from 'prettier';

import {
  TEMPLATE_VOCABULARY,
  type Vocabulary,
  containsResidual,
  renderTemplate,
} from './render.ts';
import {
  fromCarrierPath,
  listTemplateDirs,
  listTemplateFiles,
} from './template-snapshot.ts';
import { type Tier, pruneTemplate, removeRulesFor } from './tier.ts';
import {
  validateBinName,
  validateName,
  validateOwner,
  validateRepoUrl,
  validateScope,
} from './variables.ts';

/** 收尾动作: 由调用方注入真实实现, 未提供的动作不执行 */
export interface GenerateHooks {
  /** 在产物目录执行 git init (默认收尾; --no-git 时不提供) */
  gitInit?: (targetDir: string) => Promise<void> | void;
  /** 在产物目录安装依赖 (默认收尾; --no-install 时不提供) */
  install?: (targetDir: string) => Promise<void> | void;
}

export interface GenerateOptions {
  /** 模板快照目录 (通常为包内 assets/template, 测试可注入) */
  templateDir: string;
  /** 生成目标目录 (须不存在或为空) */
  targetDir: string;
  /** 用户词汇 (替换的目标值) */
  vocabulary: Vocabulary;
  /** 装备档位 (裁剪规则见 tier.ts) */
  tier: Tier;
  /** 原项目词汇 (二道自检的残留判据) */
  original: Vocabulary;
  /** 收尾动作 (缺省 = 全部跳过) */
  hooks?: GenerateHooks;
  /** 输出与错误消息语言 (缺省 zh, 向后兼容既有调用方) */
  locale?: Locale;
}

export interface GenerateResult {
  /** 实际执行过的收尾动作 (按执行顺序, 供调用方如实汇报) */
  executed: string[];
}

/**
 * 目标目录不可用 (已存在且非空 / 是文件): 生成尚未开始写入, 目标目录未被动过。
 * 调用方据此区分「拒绝类失败」与「写入后失败」: 前者不得向用户谎报半成品
 * (那是用户自己的目录), 只有后者才提示半成品保留。
 */
export class TargetRejectedError extends Error {}

const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);
const WIN32_DRIVE_REL_RE = /^[A-Za-z]:(?![/\\])/;
const WIN32_DEVICE_PREFIX_RE = /^[\\/]{2,}[?.][\\/]/;

export function stripTrailingSepPreservingRoot(
  p: string,
  isWin: boolean,
): string {
  const root = (isWin ? win32 : posix).parse(p).root;
  const stripped = p.replace(isWin ? /[\\/]+$/ : /\/+$/, '');
  if (stripped.length < root.length) return root;
  return stripped || root || p;
}

function assertTargetNoSymlinkChain(targetDir: string, locale: Locale): string {
  const isWin = process.platform === 'win32';
  if (
    WIN32_DEVICE_PREFIX_RE.test(targetDir) ||
    (isWin && WIN32_DRIVE_REL_RE.test(targetDir))
  ) {
    throw new TargetRejectedError(
      locale === 'en'
        ? `Refused unsafe device or drive-relative target path: ${targetDir}`
        : `拒绝不安全的设备路径或盘符相对目标路径: ${targetDir}`,
    );
  }
  const pathMod = isWin ? win32 : posix;
  const rawAbs = pathMod.isAbsolute(targetDir)
    ? targetDir
    : `${resolve('.').replace(/[/\\]+$/, '')}${isWin ? '\\' : '/'}${targetDir}`;
  const trimmed = stripTrailingSepPreservingRoot(rawAbs, isWin);
  const { root } = pathMod.parse(trimmed);
  const parts = trimmed
    .slice(root.length)
    .split(isWin ? /[\\/]+/ : /\/+/)
    .filter(Boolean);
  let cur = root;
  const chain: string[] = [];
  const seen = new Set<string>();
  const ancestors = new Set<string>();
  const effectiveParts = parts.filter((p) => p !== '.');
  for (let i = 0; i < effectiveParts.length; i += 1) {
    const part = effectiveParts[i]!;
    if (part === '..') {
      cur = pathMod.dirname(cur);
      continue;
    }
    cur = isWin ? win32.join(cur, part) : posix.join(cur, part);
    if (i < effectiveParts.length - 1) {
      ancestors.add(isWin ? cur.toLowerCase() : cur);
    }
    if (!seen.has(cur)) {
      seen.add(cur);
      chain.push(cur);
    }
  }
  const leaf = cur;
  for (const seg of chain) {
    const isLeaf = seg === leaf;
    const traversedAsDir = ancestors.has(isWin ? seg.toLowerCase() : seg);
    if (
      !isLeaf &&
      process.platform === 'darwin' &&
      MACOS_SYS_ROOT_LINKS.has(seg)
    ) {
      continue;
    }
    try {
      const st = lstatSync(seg);
      if (
        st.isSymbolicLink() ||
        ((!isLeaf || traversedAsDir) && !st.isDirectory())
      ) {
        throw new TargetRejectedError(
          locale === 'en'
            ? `Target path contains a symlink or non-directory ancestor (refused): ${seg}`
            : `目标路径包含符号链接或非目录祖先 (拒绝写入): ${seg}`,
        );
      }
    } catch (err) {
      if (err instanceof TargetRejectedError) throw err;
      const code = (err as NodeJS.ErrnoException).code;
      if (code === 'ENOENT' || code === 'ENOTDIR') continue;
      throw err;
    }
  }
  return leaf;
}

/** 目标目录可用性: 不存在即通过; 已存在且非空、非目录或含符号链接祖先/叶节点即拒绝 (无 --force, 覆盖风险远大于便利) */
export function assertTargetAvailable(
  targetDir: string,
  locale: Locale = 'zh',
): void {
  const resolvedLeaf = assertTargetNoSymlinkChain(targetDir, locale);
  const normalizedTarget = stripTrailingSepPreservingRoot(
    resolvedLeaf,
    process.platform === 'win32',
  );
  if (!existsSync(normalizedTarget)) return;
  if (!statSync(normalizedTarget).isDirectory()) {
    throw new TargetRejectedError(
      locale === 'en'
        ? `Target path already exists and is not a directory: ${targetDir}`
        : `目标路径已存在且不是目录: ${targetDir}`,
    );
  }
  let existingEntries: string[];
  try {
    existingEntries = readdirSync(normalizedTarget);
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    if (code === 'EACCES' || code === 'EPERM') {
      throw new TargetRejectedError(
        locale === 'en'
          ? `Target directory already exists and cannot be inspected (${code}): ${targetDir}`
          : `目标目录已存在但无权检查是否为空 (${code}): ${targetDir}`,
      );
    }
    throw err;
  }
  if (existingEntries.length > 0) {
    throw new TargetRejectedError(
      locale === 'en'
        ? `Target directory already exists and is not empty: ${targetDir} (existing directories are never overwritten; choose another path or empty it first)`
        : `目标目录已存在且非空: ${targetDir} (不覆盖已有目录; 请换一个目录或先清空)`,
    );
  }
}

/**
 * 代入变量: 模板占位词汇 (`{{NAME}}` 系) 替换为用户词汇, 文件路径与内容一并过替换面
 * (包目录 `packages/{{NAME}}/`、bin 文件 `{{BIN_NAME}}.mjs` 等都在路径里)。
 * 路径变名的旧文件删除, 末了按路径长度降序 (先深后浅) 删掉遗留的空目录。
 * 外部副作用: 原地重写 targetDir 内文件 (含改名与删空目录)。
 *
 * ### 数据流转示例
 * ```text
 * Input:  files = ['packages/{{NAME}}/package.json', 'packages/{{NAME}}-cli/bin/{{BIN_NAME}}.mjs']
 *         vocabulary = { name: 'demo-tool', scope: '@demo', binName: 'dt', owner: 'demouser',
 *                        repoUrl: 'https://github.com/demouser/demo-tool' }
 * Step 1: 逐文件对相对路径与内容执行 renderTemplate(..., vocabulary, TEMPLATE_VOCABULARY)
 *         'packages/{{NAME}}/package.json' -> 'packages/demo-tool/package.json'
 *         内容 '"name": "{{SCOPE}}/{{NAME}}"' -> '"name": "@demo/demo-tool"'
 * Step 2: 路径变化时写新文件 (保留 mode) 并删旧文件, 末尾自底向上 rmdir 空壳目录
 * Output: targetDir 内路径与内容均完成占位代入
 * ```
 */
function substituteVocabulary(
  targetDir: string,
  vocabulary: Vocabulary,
): Set<string> {
  const changed = new Set<string>();
  for (const rel of listTemplateFiles(targetDir)) {
    const srcPath = join(targetDir, rel);
    const { mode } = statSync(srcPath);
    const next = renderTemplate(rel, vocabulary, TEMPLATE_VOCABULARY);
    const source = readFileSync(srcPath, 'utf8');
    const rendered = renderTemplate(source, vocabulary, TEMPLATE_VOCABULARY);
    if (next === rel) {
      if (rendered !== source) {
        writeFileSync(srcPath, rendered, { mode });
        changed.add(rel);
      }
      continue;
    }
    const destination = join(targetDir, next);
    mkdirSync(dirname(destination), { recursive: true });
    writeFileSync(destination, rendered, { mode });
    if (process.platform !== 'win32') chmodSync(destination, mode);
    rmSync(srcPath);
    changed.add(next);
  }
  // 先深后浅 (路径长度降序即深度降序): 只有子目录清空后父目录才可能空
  for (const rel of listTemplateDirs(targetDir).sort(
    (left, right) => right.length - left.length,
  )) {
    const full = join(targetDir, rel);
    if (existsSync(full) && readdirSync(full).length === 0) rmdirSync(full);
  }
  return changed;
}

/**
 * 载体还原: 把模板的落包载体名 (如 `_gitignore`) 改回 npm 打包机制剔除的真实名 (`.gitignore`);
 * 非载体名原样不动。只改名, 不动内容。
 * 外部副作用: 原地重命名 targetDir 内文件 (仅命中载体表的路径)。
 */
function restoreCarrierNames(targetDir: string): string[] {
  const restoredPaths: string[] = [];
  for (const rel of listTemplateFiles(targetDir)) {
    const restored = fromCarrierPath(rel);
    if (restored === rel) continue;
    renameSync(join(targetDir, rel), join(targetDir, restored));
    restoredPaths.push(restored);
  }
  return restoredPaths;
}

/**
 * 格式化收口: 仅对内容实际变更或新建 (含改名) 的文件按产物自带 `.prettierrc` / `.prettierignore`
 * 以有界并发跑 prettier, 使变更后的产物回到 prettier 稳定态 (未变更的模板文件在构建期已稳定)。
 * 插件取生成器自带的绝对路径 (产物的 `.prettierrc` 只声明插件名, 此刻依赖未装解析不到)。
 * 外部副作用: 按格式化结果原地重写 targetDir 内文件 (仅变更文件落盘)。
 *
 * ### 数据流转示例
 * ```text
 * Input:  root/.prettierrc + 可选 root/.prettierignore + 变更文件相对路径集
 * Step 1: 解析生成器内 `@trivago/prettier-plugin-sort-imports` 绝对路径并合并 `.prettierrc`
 * Step 2: 以有界并发逐文件调 getFileInfo (跳过 ignored 或无 parser 文件), 格式化有变化的文件写回
 * Output: return void (targetDir 内变更文件回到 prettier 稳定态)
 * ```
 */
async function formatTree(
  root: string,
  changedRels: ReadonlySet<string>,
): Promise<void> {
  const configPath = join(root, '.prettierrc');
  if (!existsSync(configPath)) {
    throw new Error(
      `模板缺少 .prettierrc: 无可用的格式化收口配置 (模板形态预期不符)`,
    );
  }
  const rels = [...changedRels]
    .filter((rel) => {
      try {
        return statSync(join(root, rel)).isFile();
      } catch {
        return false;
      }
    })
    .sort();
  if (rels.length === 0) return;

  const prettier = await import('prettier');
  const prettierPlugin = createRequire(import.meta.url).resolve(
    '@trivago/prettier-plugin-sort-imports',
  );
  const raw = JSON.parse(readFileSync(configPath, 'utf8')) as Prettier.Options;
  const options: Prettier.Options = { ...raw, plugins: [prettierPlugin] };
  const ignorePath = join(root, '.prettierignore');
  const fileInfoOptions: Prettier.FileInfoOptions = {
    plugins: [prettierPlugin],
    resolveConfig: false,
  };
  if (existsSync(ignorePath)) fileInfoOptions.ignorePath = ignorePath;

  const formatOne = async (rel: string): Promise<void> => {
    const filePath = join(root, rel);
    const info = await prettier.getFileInfo(filePath, fileInfoOptions);
    if (info.ignored || info.inferredParser === null) return;
    const source = readFileSync(filePath, 'utf8');
    let output: string;
    try {
      output = await prettier.format(source, {
        ...options,
        filepath: filePath,
      });
    } catch (error) {
      throw new Error(
        `格式化收口失败于 ${rel}: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
    if (output !== source) writeFileSync(filePath, output);
  };

  const concurrency = Math.min(8, Math.max(1, availableParallelism()));
  let cursor = 0;
  let firstError: Error | undefined;
  const workers = Array.from(
    { length: Math.min(concurrency, rels.length) },
    async () => {
      for (;;) {
        if (firstError !== undefined) return;
        const index = cursor;
        cursor += 1;
        if (index >= rels.length) return;
        try {
          await formatOne(rels[index]!);
        } catch (error) {
          if (firstError === undefined) {
            firstError =
              error instanceof Error ? error : new Error(String(error));
          }
          return;
        }
      }
    },
  );
  await Promise.all(workers);
  if (firstError !== undefined) throw firstError;
}

/**
 * 二道自检: 生成物全树扫描, 路径与内容均不得残留模板占位形态 (含 `TEMPLATE_VOCABULARY` 原始字面量
 * 兜底检查) 与原项目词汇。原词汇判据传入 `vocabulary` 遮蔽合法同名/超集取值 (如用户 owner 与本仓同名),
 * 避免误报同时仍能抓出同文件混杂的真残留。
 */
function assertNoResidual(
  targetDir: string,
  vocabulary: Vocabulary,
  original: Vocabulary,
): void {
  const placeholderLiterals = Object.values(TEMPLATE_VOCABULARY).filter(
    (value): value is string => typeof value === 'string' && value.length > 0,
  );
  const leftovers: string[] = [];
  for (const rel of listTemplateFiles(targetDir)) {
    const text = readFileSync(join(targetDir, rel), 'utf8');
    const hasPlaceholder =
      containsResidual(rel, TEMPLATE_VOCABULARY) ||
      containsResidual(text, TEMPLATE_VOCABULARY) ||
      placeholderLiterals.some(
        (literal) => rel.includes(literal) || text.includes(literal),
      );
    if (hasPlaceholder) {
      leftovers.push(`${rel} (模板占位形态残留)`);
    }
    if (
      containsResidual(rel, original, vocabulary) ||
      containsResidual(text, original, vocabulary)
    ) {
      leftovers.push(`${rel} (原项目词汇残留)`);
    }
  }
  if (leftovers.length > 0) {
    throw new Error(
      `二道自检未过, 生成物仍含未替换形态:\n  ${leftovers.join('\n  ')}`,
    );
  }
}

/** 收尾: 按调用方提供的 hook 逐项执行 (顺序即执行序), 返回实际执行过的动作名 */
async function runHooks(
  hooks: GenerateHooks,
  targetDir: string,
  locale: Locale = 'zh',
): Promise<string[]> {
  const executed: string[] = [];
  if (hooks.gitInit !== undefined) {
    await hooks.gitInit(targetDir);
    executed.push('git init');
  }
  if (hooks.install !== undefined) {
    await hooks.install(targetDir);
    executed.push(locale === 'en' ? 'bun install' : '依赖安装');
  }
  return executed;
}

/**
 * 防御式词汇校验: 即便调用方绕过 CLI `resolveVocabulary` 直调 `generateProject`, 也拒绝
 * 会导致路径穿越/模板注入的非法词汇 (name/scope/binName/owner/repoUrl 与可选的 author)。
 */
function assertVocabularySafe(vocabulary: Vocabulary, locale: Locale): void {
  const checks: readonly (readonly [string, string | null])[] = [
    ['name', validateName(vocabulary.name, locale)],
    ['scope', validateScope(vocabulary.scope, locale)],
    ['binName', validateBinName(vocabulary.binName, locale)],
    ['owner', validateOwner(vocabulary.owner, locale)],
    ['repoUrl', validateRepoUrl(vocabulary.repoUrl, locale)],
  ];
  for (const [field, error] of checks) {
    if (error !== null) {
      throw new Error(
        locale === 'en'
          ? `Invalid vocabulary field ${field}: ${error}`
          : `非法词汇字段 ${field}: ${error}`,
      );
    }
  }
  if (
    vocabulary.author !== undefined &&
    (vocabulary.author.length > 200 || /\p{Cc}/u.test(vocabulary.author))
  ) {
    throw new Error(
      locale === 'en'
        ? 'Invalid vocabulary field author: contains unsafe characters'
        : '非法词汇字段 author: 含不安全字符',
    );
  }
}

/**
 * 生成独立的新项目目录 (全流程见文件头)。
 *
 * 失败语义: 目标不可用抛 `TargetRejectedError` (未写入); 写入开始后任一步抛错即中止,
 * 已落盘的半成品目录保留 (不静默清理), 由调用方如实指出。
 *
 * ### 数据流转示例
 * ```text
 * Input:  options = { templateDir: '<pkg>/assets/template', targetDir: '/work/my-tool',
 *                     vocabulary: { name: 'my-tool', ..., binName: 'my-tool' }, tier: 'core',
 *                     original: ORIGINAL, hooks: { gitInit: fn } }
 * Step 1: assertTargetAvailable('/work/my-tool') -> cpSync 快照 -> restoreCarrierNames (_gitignore/_npmrc 还原)
 * Step 2: pruneTemplate(core) 删 tech-debt.md、lint-dependency-direction.{ts,test.ts},
 *         同步摘除 ci.ts 的 lint:deps 步骤并更新 docs/designs/README.md 技术债行
 * Step 3: substituteVocabulary 代入用户词汇 -> formatTree 跑 prettier -> assertNoResidual 零残留自检
 * Step 4: runHooks 执行 gitInit -> executed = ['git init']
 * Output: return { executed: ['git init'] }
 * ```
 */
export async function generateProject(
  options: GenerateOptions,
): Promise<GenerateResult> {
  const { templateDir, targetDir, vocabulary, tier, original } = options;
  const locale = options.locale ?? 'zh';
  assertVocabularySafe(vocabulary, locale);

  const resolvedLeaf = assertTargetNoSymlinkChain(targetDir, locale);
  assertTargetAvailable(targetDir, locale);
  cpSync(templateDir, resolvedLeaf, { recursive: true });
  const changedFiles = new Set<string>();
  for (const rel of restoreCarrierNames(resolvedLeaf)) changedFiles.add(rel);
  for (const rel of pruneTemplate(resolvedLeaf, removeRulesFor(tier))) {
    changedFiles.add(rel);
  }
  for (const rel of substituteVocabulary(resolvedLeaf, vocabulary)) {
    changedFiles.add(rel);
  }
  await formatTree(resolvedLeaf, changedFiles);
  assertNoResidual(resolvedLeaf, vocabulary, original);

  const executed = await runHooks(options.hooks ?? {}, resolvedLeaf, locale);
  return { executed };
}

export {
  type HookSpawnResult,
  type HookSpawner,
  buildBatchInvocation,
  cleanInstallEnv,
  createGitInitHook,
  createInstallHook,
  resolveFallbackBunExecutable,
  resolveHookCommand,
} from './generate-hooks.ts';
