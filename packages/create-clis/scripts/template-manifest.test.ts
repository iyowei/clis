/**
 * 骨架白名单登记表单测: 形状 / 存在性 / 词汇口径 / 零业务边界四道体检。
 *
 * 清单采用「纯白名单」口径 (只列新建零业务 clis 工程骨架所需的最小核心文件):
 * - 仓内新增业务产品、私有共享库、仓级运维脚本、草稿笔记或 `.agents/` 技能无需在清单登记排除;
 * - snapshot 条目不得含原项目词汇 (含了就该走 generalize 替换或 reset);
 * - generalize 条目必须含原项目词汇 (不含即登记口径漂移);
 * - 白名单只允许包含工程骨架与单一载体双包 (`packages/sweep/` 与 `packages/sweep-cli/`), 严禁混入其它业务包或仓级私有设施。
 */
import { describe, expect, test } from 'bun:test';

import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { join, posix } from 'node:path';

import { DEFAULT_SKELETON_ROOT } from './build-template.ts';
import { REPO_ROOT, TEMPLATE_MANIFEST } from './template-manifest.ts';

/**
 * 原项目可识别词汇 (分类判据口径): 一律为无歧义复合形态 ——
 * 原包名 (含 `-cli` 变体前缀) / 原 scope / 原 bin 名 / 裸仓库 slug / 原 owner
 * (repoUrl 形态由 owner 覆盖) / 作者名形态 (LICENSE 与 package.json author,
 * spec 词汇表 `{{OWNER}}` 行的位置约定)。
 *
 * 收窄边界 (二轮裁定): 裸词 `sweep` / `clis` 不入词面 —— 子串匹配会误伤 `sweepStale`
 * (动词义标识符, 替换后连字符入词成语法错误) 与 `create-clis` (生成器包名, 替换后
 * 指向生成物里不存在的包); 产品义只认 `sweep-node-modules` / `sweep-nm` / `@iyowei` /
 * `iyowei/clis` 这类复合面, 落不进复合面的按条目 note 移交。
 */
const VOCABULARY = [
  'packages/sweep-cli',
  'packages\\sweep-cli',
  'packages/sweep/',
  'packages\\sweep\\',
  'sweep-cli',
  'bin/sweep',
  'bin\\sweep',
  'sweep: ',
  '`sweep`',
  '`sweep ',
  '@iyowei',
  'iyowei/clis',
  'iyowei',
  'iTonyYo',
] as const;

/** 文件内容是否含原项目词汇 */
function containsVocabulary(file: string): boolean {
  const content = readFileSync(join(REPO_ROOT, file), 'utf8');
  return VOCABULARY.some((term) => content.includes(term));
}

describe('TEMPLATE_MANIFEST 形状 (纯白名单)', () => {
  test('路径非空 / 相对 / 无首尾空白 / 无重复, 三类入模处置齐备', () => {
    const paths = TEMPLATE_MANIFEST.map((entry) => entry.path);
    for (const entry of TEMPLATE_MANIFEST) {
      expect(entry.path.length, '路径不得为空').toBeGreaterThan(0);
      expect(entry.path, '路径须无首尾空白').toBe(entry.path.trim());
      expect(entry.path.startsWith('/'), '路径须相对仓库根').toBe(false);
    }
    expect(new Set(paths).size, '路径不得重复').toBe(paths.length);
    const dispositions = new Set(TEMPLATE_MANIFEST.map((e) => e.disposition));
    expect([...dispositions].sort()).toEqual([
      'generalize',
      'reset',
      'snapshot',
    ]);
  });

  test('reset 条目必写来源说明 (note), 对应骨架存在且目录记法一致', () => {
    for (const entry of TEMPLATE_MANIFEST) {
      if (entry.disposition !== 'reset') continue;
      expect(entry.note, `${entry.path} 缺 note`).toBeTruthy();
      const skeletonAbs = join(DEFAULT_SKELETON_ROOT, entry.path);
      expect(
        existsSync(skeletonAbs),
        `${entry.path} 在 template-skeletons/ 中缺失`,
      ).toBe(true);
      const isDir = statSync(skeletonAbs).isDirectory();
      expect(
        entry.path.endsWith('/'),
        `${entry.path} 目录记法不一致 (目录以 / 收尾)`,
      ).toBe(isDir);
    }
  });

  test('snapshot / generalize 条目在仓库根真实存在且为文件', () => {
    for (const entry of TEMPLATE_MANIFEST) {
      if (
        entry.disposition !== 'snapshot' &&
        entry.disposition !== 'generalize'
      )
        continue;
      const abs = join(REPO_ROOT, entry.path);
      expect(existsSync(abs), `${entry.path} 不存在`).toBe(true);
      expect(statSync(abs).isFile(), `${entry.path} 应为文件`).toBe(true);
    }
  });

  test('零业务边界: 白名单仅引用骨架配置与单一载体双包, 严禁混入其它业务包或仓级私有设施', () => {
    const allowedCarrierPackages = new Set([
      'packages/sweep',
      'packages/sweep-cli',
    ]);
    const forbiddenPrefixes = [
      '.agents/',
      'install.sh',
      'install.ps1',
      'bun.lock',
      '.mailmap',
      '.github/workflows/skills.yml',
      '.github/workflows/homebrew-tap.yml',
      'scripts/homebrew-',
      'scripts/install.',
    ];
    for (const entry of TEMPLATE_MANIFEST) {
      const pkgMatch = entry.path.match(/^(packages\/[^/]+)(?:\/|$)/);
      if (pkgMatch !== null) {
        expect(
          allowedCarrierPackages.has(pkgMatch[1]!),
          `白名单不得引入非载体包: ${entry.path}`,
        ).toBe(true);
      }
      for (const prefix of forbiddenPrefixes) {
        expect(
          entry.path.startsWith(prefix),
          `白名单不得引入仓级私有设施: ${entry.path}`,
        ).toBe(false);
      }
    }
  });
});

describe('TEMPLATE_MANIFEST 词汇口径', () => {
  test('snapshot 条目不得含原项目词汇', () => {
    const dirty = TEMPLATE_MANIFEST.filter(
      (entry) =>
        entry.disposition === 'snapshot' && containsVocabulary(entry.path),
    ).map((entry) => entry.path);
    expect(dirty, '含词汇的文件应标 generalize (或 reset)').toEqual([]);
  });

  test('generalize 条目必须含原项目词汇', () => {
    const empty = TEMPLATE_MANIFEST.filter(
      (entry) =>
        entry.disposition === 'generalize' && !containsVocabulary(entry.path),
    ).map((entry) => entry.path);
    expect(empty, '不含词汇的文件应标 snapshot').toEqual([]);
  });

  test('词面收窄边界: 子串误伤形态不判词, 复合形态可判证', () => {
    // 裸 clis 误伤 create-clis (生成器包名); 裸 sweep 误伤动词义标识符与英文句子
    for (const falsePositive of [
      'create-clis',
      'sweepStale',
      'to sweep node_modules',
    ]) {
      expect(
        VOCABULARY.some((term) => falsePositive.includes(term)),
        `${falsePositive} 不应命中判词面`,
      ).toBe(false);
    }
    for (const hit of [
      '@iyowei/sweep',
      'packages/sweep-cli',
      'bin/sweep.mjs',
      'bin\\sweep.mjs',
      '`sweep`',
      '`sweep --help`',
      'iyowei/clis',
      'iTonyYo',
    ]) {
      expect(
        VOCABULARY.some((term) => hit.includes(term)),
        `${hit} 应命中判词面`,
      ).toBe(true);
    }
  });

  test('R13-B01: 模板内全部 .ts/.mjs 的相对导入闭包均已纳入 TEMPLATE_MANIFEST (防拆文件漏入模)', () => {
    const included = new Set<string>();
    const collectDir = (absDir: string, relPrefix: string): void => {
      for (const ent of readdirSync(absDir, { withFileTypes: true })) {
        const rel = `${relPrefix}${ent.name}`;
        const abs = join(absDir, ent.name);
        if (ent.isDirectory()) collectDir(abs, `${rel}/`);
        else included.add(rel);
      }
    };
    for (const entry of TEMPLATE_MANIFEST) {
      if (entry.path.endsWith('/')) {
        collectDir(join(DEFAULT_SKELETON_ROOT, entry.path), entry.path);
      } else {
        included.add(entry.path);
      }
    }

    const importLineRe =
      /^\s*(?:import|export)\b[^'"]*['"](\.\.?\/[^'"]+)['"]|^\s*\}\s*from\s*['"](\.\.?\/[^'"]+)['"]/gm;
    const missing: string[] = [];
    for (const entry of TEMPLATE_MANIFEST) {
      if (
        entry.disposition !== 'snapshot' &&
        entry.disposition !== 'generalize'
      ) {
        continue;
      }
      if (!/\.(?:ts|mts|js|mjs)$/.test(entry.path)) continue;
      const src = readFileSync(join(REPO_ROOT, entry.path), 'utf8');
      for (const match of src.matchAll(importLineRe)) {
        const spec = match[1] ?? match[2] ?? '';
        if (spec === '' || !/\.(?:ts|mts|js|mjs|json)$/.test(spec)) continue;
        const resolved = posix.normalize(
          posix.join(posix.dirname(entry.path), spec),
        );
        if (resolved.startsWith('../')) continue;
        if (!included.has(resolved)) {
          missing.push(`${entry.path} -> ${spec} (缺少 ${resolved})`);
        }
      }
    }
    expect(missing).toEqual([]);
  });
});
