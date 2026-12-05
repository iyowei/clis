/**
 * 候选 A (历史对照实现, 非生产入口): 单技术栈 `node_modules` 手写剪枝递归扫描器。
 * 定位: 供对撞测试与性能基准作基线对照 (生产门面 scan.ts 已切换至支持多预设/规则的 scan-parallel.ts)。
 * 策略: 命中 `node_modules` 即记录并停止下钻; 排除名单与 `.git` 进入目录时判定; 白名单自命中的那一级起对整棵子树生效;
 * 红线: 不跟随符号链接; 命中按 `realpath` 去重并按 `target` 码点升序输出, 不产名单命中统计。
 */
import type { Dirent } from 'node:fs';
import { readdir, realpath } from 'node:fs/promises';
import { join } from 'node:path';

import { SweepError } from './errors.ts';
import { isFilesystemRootBody, nativeStyle } from './guard.ts';
import { loc } from './locale.ts';
import type {
  ScanHit,
  ScanOptions,
  ScanResult,
  Scanner,
  SweepWarning,
} from './types.ts';

const NODE_MODULES = 'node_modules';
const GIT_DIR = '.git';

/** target 升序比较 (码点序, 不依赖 locale, 保证跨平台输出稳定) */
function compareTarget(a: ScanHit, b: ScanHit): number {
  if (a.target < b.target) return -1;
  if (a.target > b.target) return 1;
  return 0;
}

export function createPruningScanner(): Scanner {
  return {
    name: 'prune',
    /**
     * 遍历各根, 收集直接包含 node_modules 的项目目录。
     * 外部副作用: 只读文件系统 (readdir / realpath), 不写入。
     *
     * ### 数据流转示例
     * ```text
     * Input: roots = ['/w'], exclude = ['container'], include = []
     *   磁盘树 = /w/container/beta/node_modules, /w/alpha/node_modules/dep/node_modules
     * 步骤 1: 根按 realpath 去重 (同一真实根只遍历一次; 嵌套根仍逐个遍历, 命中在收集阶段按 realpath 去重)
     * 步骤 2: 递归下探, 进入目录时判定 exclude 与 .git (include 为空不过滤):
     *   /w/container -> 命中 exclude, 整棵子树跳过
     *   /w/alpha -> 见 node_modules, 记录后剪枝 (内层 dep/node_modules 不再下探)
     * 步骤 3: 命中按 realpath 去重后按 target 码点升序排序
     * Output: hits = [{ project: '/w/alpha', target: '/w/alpha/node_modules', root: '/w' }], warnings = []
     * ```
     */
    async scan(options: ScanOptions): Promise<ScanResult> {
      const { locale } = options;
      const cancelMsg = loc(
        locale,
        '扫描在遍历任务检查点被取消',
        'Scan cancelled at directory traversal checkpoint',
      );
      if (options.signal?.aborted) {
        throw new SweepError('CANCELLED', cancelMsg, { phase: 'scan' });
      }
      const warnings: SweepWarning[] = [];
      const exclude = new Set(options.exclude);
      const include = new Set(options.include);
      /** 去重键 = target 的 realpath; 值为对外输出 (target 保留调用方拼写, 不被 realpath 改写) */
      const hitsByRealTarget = new Map<string, ScanHit>();

      // 根去重: 同一 realpath 只遍历一次; 不存在或指向文件系统根的根记告警后跳过
      const style = options.style ?? nativeStyle();
      const seenRoots = new Set<string>();
      const roots: string[] = [];
      for (const root of options.roots) {
        if (isFilesystemRootBody(root, style)) {
          warnings.push({
            code: 'SCAN_ROOT_UNAVAILABLE',
            message: loc(
              locale,
              `拒绝扫描文件系统根目录, 已跳过: ${root}`,
              `Refused to scan filesystem root directory, skipped: ${root}`,
            ),
            path: root,
          });
          continue;
        }
        const key = await realpath(root).catch(() => null);
        if (key === null || isFilesystemRootBody(key, style)) {
          warnings.push({
            code: 'SCAN_ROOT_UNAVAILABLE',
            message: loc(
              locale,
              key === null
                ? `根不可用, 已跳过: ${root}`
                : `根解析至文件系统根目录, 已跳过: ${root} -> ${key}`,
              key === null
                ? `Skipped unavailable root: ${root}`
                : `Skipped root resolving to filesystem root: ${root} -> ${key}`,
            ),
            path: root,
          });
          continue;
        }
        if (seenRoots.has(key)) continue;
        seenRoots.add(key);
        roots.push(root);
      }

      // 热路径 = 目录遍历: 单次 readdir withFileTypes 取类型, 免逐个 lstat
      // included: 自根到本目录的路径上是否已命中白名单 (白名单为空时开局即真)
      const walk = async (
        dir: string,
        included: boolean,
        root: string,
      ): Promise<void> => {
        // 取消检查点 (每个遍历任务开始前): 被 abort 即 reject, 语义是「本次未完成」而非「结果为空」
        if (options.signal?.aborted) {
          throw new SweepError('CANCELLED', cancelMsg, { phase: 'scan' });
        }
        let entries: Dirent[];
        try {
          entries = await readdir(dir, { withFileTypes: true });
        } catch {
          warnings.push({
            code: 'SCAN_DIR_UNREADABLE',
            message: loc(
              locale,
              `目录不可读, 已跳过: ${dir}`,
              `Skipped unreadable directory: ${dir}`,
            ),
            path: dir,
          });
          return;
        }

        for (const entry of entries) {
          // 符号链接 (含指向目录的) 的 dirent 类型为 symlink, 此处一并跳过, 不跟进
          if (!entry.isDirectory()) continue;

          const name = entry.name;
          if (name === NODE_MODULES) {
            // 命中即剪枝, 不下钻; 白名单非空且本路径一级未命中时不记录 (排除已在上级剪掉)
            if (!included) continue;
            // realpath 仅作去重键, 失败时退回字面路径
            const target = join(dir, name);
            const key = await realpath(target).catch(() => target);
            if (!hitsByRealTarget.has(key)) {
              const hit: ScanHit = { project: dir, target, root };
              hitsByRealTarget.set(key, hit);
              options.onProgress?.({ kind: 'hit', hit });
            }
            continue;
          }
          if (name.toLowerCase() === GIT_DIR || exclude.has(name)) continue;

          await walk(join(dir, name), included || include.has(name), root);
        }
      };

      for (const root of roots) {
        await walk(root, include.size === 0, root);
      }

      const hits = [...hitsByRealTarget.values()].sort(compareTarget);
      // 名单统计为胜出候选 (parallel) 的增强契约, 历史候选恒为空数组 (对撞测试只覆盖 hits 与告警条数)
      return { hits, warnings, excludeMatches: [], includeMatches: [] };
    },
  };
}
