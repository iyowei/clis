/**
 * 删除前安全复核链 (内部模块, 供 `delete.ts` 专用, 依赖 `guard.ts` 路径原语)。
 * 职责: 同步形态与归属根硬检 (`resolveTargetRootSync`, 支持 `allowGeneralTargets` 安全叶名放行) +
 * 异步全链并发实时 `lstat` (`reviewPathOnDisk`, 覆盖根完整祖先链与根至目标父目录尾链)。
 * 红线: `prepareReviewRoots` 只缓存路径文本, 严禁缓存任何 `lstat` 结果; 任一级检出非目录即返回 `aborted`
 * 触发整批中止, 消失或不可核验仅阻断本条 `failed` (`partialRisk: false`, 未动磁盘); 不导出至发行 `.d.ts`。
 */
import { lstat } from 'node:fs/promises';

import type { AbortCode, RemoveFailureCode } from './codes.ts';
import { isUnsafeWinAnchorPath, isWinUnsafeSegment } from './guard-device.ts';
import {
  type PathStyle,
  anchorChainPaths,
  dedupeKey,
  hasNodeModulesLeaf,
  hasSafeTargetLeaf,
  insideAnyRoot,
  isFilesystemRootBody,
} from './guard.ts';
import { type SweepLocale, loc } from './locale.ts';

/** 常见错误码的人话映射, 未收录的码回落通用提示 */
export const ERROR_HINTS: Record<string, string> = {
  EACCES: '权限不足, 拒绝删除',
  EPERM: '操作不被允许',
  EBUSY: '目标被占用',
  ENOTEMPTY: '目录非空',
  EROFS: '目标位于只读文件系统',
};

const ERROR_HINTS_EN: Record<string, string> = {
  EACCES: 'permission denied, refused to remove',
  EPERM: 'operation not permitted',
  EBUSY: 'target is busy',
  ENOTEMPTY: 'directory not empty',
  EROFS: 'target is on a read-only filesystem',
};

/** fs 错误对象的最小形态 (避免依赖 NodeJS 命名空间) */
export interface FsError {
  code?: string;
  message?: string;
}

/** 错误码到人话前缀 */
export function describeCode(error: unknown, locale?: SweepLocale): string {
  const fsError = error as FsError | null;
  const code = fsError?.code;
  if (typeof code !== 'string' || code === '') {
    return loc(
      locale,
      `未知错误: ${fsError?.message ?? String(error)}`,
      `Unknown error: ${fsError?.message ?? String(error)}`,
    );
  }
  const hint =
    locale === 'en'
      ? (ERROR_HINTS_EN[code] ?? 'removal failed')
      : (ERROR_HINTS[code] ?? '删除未成功');
  return `${code}: ${hint}`;
}

/** 复核阶段自身出错 (未尝试删除, 故不附「内容可能已残缺」提示) */
function describeReviewError(
  target: string,
  path: string,
  error: unknown,
  locale?: SweepLocale,
): string {
  const detail = describeCode(error, locale);
  return loc(
    locale,
    `安全复核未完成 (${detail}) (目标: ${target}; 组件: ${path}; 未执行删除)`,
    `Safety re-check incomplete (${detail}) (target: ${target}; component: ${path}; not removed)`,
  );
}

/** 复核时链上组件消失 (ENOENT) 的可读串 */
function describeVanishedReview(
  target: string,
  path: string,
  locale?: SweepLocale,
): string {
  return loc(
    locale,
    `安全复核未完成 (ENOENT: 路径组件消失) (目标: ${target}; 组件: ${path}; 请复查目标是否仍存在; 未执行删除; 若目标确已不存在, 可忽略此条)`,
    `Safety re-check incomplete (ENOENT: path component vanished) (target: ${target}; component: ${path}; verify whether target still exists; not removed; ignore if already gone)`,
  );
}

/** 信任根最小形态 (与 delete.ts 的 TrustRoot 同形, 避免循环依赖) */
interface ReviewRoot {
  configured: string;
  real: string;
  /** 可选预计算的完整祖先路径字符串列表 (仅缓存路径文本, 严禁缓存 lstat 结果) */
  ancestorChain?: readonly string[];
}

/** 复核产出的整批中止信息 (与 AbortedBatch 同形) */
interface ReviewAbort {
  target: string;
  code: AbortCode;
  message: string;
  path?: string;
}

/** 复核产出的单条失败信息 (与 TargetFailure 同形) */
interface ReviewFailure {
  target: string;
  code: RemoveFailureCode;
  errno?: string;
  message: string;
  partialRisk: boolean;
}

/** 逐条删除前复核结论: ok 放行进 rm; aborted 触发整批中止; failed 仅阻断本条 */
export type PreRmReview =
  | { kind: 'ok' }
  | { kind: 'aborted'; aborted: ReviewAbort }
  | { kind: 'failed'; failure: ReviewFailure };

type ReviewFinding =
  | { kind: 'unsafe'; path: string }
  | { kind: 'vanished'; path: string }
  | { kind: 'unverified'; path: string; error: unknown };

/** 复核尾链: 自 root 下一级至 target 父目录 (root 本身已含于根祖先链末项, 消除重复 lstat) */
function tailComponentChain(
  root: string,
  target: string,
  style: PathStyle,
): string[] {
  const fold = (p: string): string =>
    style.caseInsensitive ? p.toLowerCase() : p;
  const rel = style.ops.relative(fold(root), fold(target));
  const chain: string[] = [];
  let cursor = root;
  for (const part of rel.split(style.ops.sep).slice(0, -1)) {
    cursor = style.ops.join(cursor, part);
    chain.push(cursor);
  }
  return chain;
}

/**
 * 目标形态前置校验 (公开写原语 fail-closed 防线):
 * 拒绝含尾分隔符 (防 fs.rm 跟随末段符号链接)、含 `.` / `..` 段 (防 relative 词法消去跳过中间符号链接)
 * 或末段不合规的目标 (缺省须为 `node_modules`; `allowGeneralTargets = true` 时走 `hasSafeTargetLeaf`);
 * 合法返回 null, 违约返回中文原因。
 */
function targetShapeViolation(
  target: string,
  style: PathStyle,
  allowGeneralTargets = false,
  locale?: SweepLocale,
): string | null {
  if (target.endsWith('/') || target.endsWith('\\')) {
    return loc(
      locale,
      `安全复核失败 (目标路径不得含尾分隔符): ${target}`,
      `Safety re-check failed (target path must not end with separator): ${target}`,
    );
  }
  const isWin = style.name === 'win32';
  if (isWin && isUnsafeWinAnchorPath(target)) {
    return loc(
      locale,
      `安全复核失败 (拒绝 Win32 盘符相对路径或设备命名空间前缀): ${target}`,
      `Safety re-check failed (refused Win32 drive-relative or device namespace path): ${target}`,
    );
  }
  const tail = isWin
    ? target.slice(style.ops.parse(target).root.length)
    : target;
  const segments = isWin ? tail.split(/[\\/]+/) : tail.split('/');
  if (
    segments.some(
      (segment) =>
        segment !== '' &&
        (segment === '.' ||
          segment === '..' ||
          (isWin && isWinUnsafeSegment(segment))),
    )
  ) {
    return loc(
      locale,
      `安全复核失败 (目标路径含非法相对段、尾点空格或备用数据流): ${target}`,
      `Safety re-check failed (target path contains invalid relative segment, trailing dot/space, or ADS): ${target}`,
    );
  }
  if (allowGeneralTargets) {
    if (!hasSafeTargetLeaf(target, style)) {
      return loc(
        locale,
        `安全复核失败 (路径末段不合法): ${target}`,
        `Safety re-check failed (invalid target leaf name): ${target}`,
      );
    }
  } else if (!hasNodeModulesLeaf(target, style)) {
    return loc(
      locale,
      `安全复核失败 (路径末段不是 node_modules): ${target}`,
      `Safety re-check failed (target leaf name is not node_modules): ${target}`,
    );
  }
  return null;
}

/**
 * 信任根完整祖先链: 先收 configured 的全祖先链 (检出配置拼写及任意上层被换位),
 * 再补 real 祖先链中未重复的级 (去重防重复 lstat)。
 */
function rootAncestorChain(root: ReviewRoot, style: PathStyle): string[] {
  const chain: string[] = [];
  const seen = new Set<string>();
  const append = (raw: string): void => {
    for (const step of anchorChainPaths(raw, style)) {
      const key = dedupeKey(step, style);
      if (seen.has(key)) continue;
      seen.add(key);
      chain.push(step);
    }
  };
  append(root.configured);
  append(root.real);
  return chain;
}

/** 为批次内信任根预计算静态祖先链路径字符串 (仅字符串数组, 绝不缓存任何 lstat 状态) */
export function prepareReviewRoots(
  roots: readonly ReviewRoot[],
  style: PathStyle,
): ReviewRoot[] {
  return roots.map((root) => ({
    configured: root.configured,
    real: root.real,
    ancestorChain: rootAncestorChain(root, style),
  }));
}

/** 并发实时 lstat 整条复核链并严格按链序返回首个异常 (既提速又收窄单条 TOCTOU 窗口) */
async function probeChainConcurrently(
  chain: readonly string[],
): Promise<(ReviewFinding | null)[]> {
  return Promise.all(
    chain.map(async (path): Promise<ReviewFinding | null> => {
      try {
        const stats = await lstat(path);
        return stats.isDirectory() ? null : { kind: 'unsafe', path };
      } catch (error) {
        const code = (error as FsError | null)?.code;
        if (code === 'ENOENT') return { kind: 'vanished', path };
        return { kind: 'unverified', path, error };
      }
    }),
  );
}

/** 将复核阶段的 vanished / unverified 转为单条失败对象 (未执行删除, partialRisk 恒 false) */
function toReviewFailure(
  target: string,
  finding: Extract<ReviewFinding, { kind: 'vanished' | 'unverified' }>,
  locale?: SweepLocale,
): ReviewFailure {
  if (finding.kind === 'vanished') {
    return {
      target,
      code: 'REVIEW_COMPONENT_VANISHED',
      errno: 'ENOENT',
      message: describeVanishedReview(target, finding.path, locale),
      partialRisk: false,
    };
  }
  return {
    target,
    code: 'REVIEW_UNVERIFIED',
    errno: (finding.error as FsError | null)?.code,
    message: describeReviewError(target, finding.path, finding.error, locale),
    partialRisk: false,
  };
}

/** 同步前置校验结果 */
export type SyncReviewResult =
  { kind: 'ok'; root: ReviewRoot } | { kind: 'aborted'; aborted: ReviewAbort };

/**
 * 同步前置校验 (零 await, 确保在并发 pump() 派发下一条前即可同步置起 aborted 停泵):
 * 校验目标形态 (尾分隔符 / `.` / `..` / 末段合规, 受 `allowGeneralTargets` 控制) 与归属信任根。
 */
export function resolveTargetRootSync(
  target: string,
  roots: readonly ReviewRoot[],
  style: PathStyle,
  allowGeneralTargets = false,
  locale?: SweepLocale,
): SyncReviewResult {
  const violation = targetShapeViolation(
    target,
    style,
    allowGeneralTargets,
    locale,
  );
  if (violation !== null) {
    return {
      kind: 'aborted',
      aborted: {
        target,
        code: 'REVIEW_NOT_UNDER_ANY_ROOT',
        message: violation,
        path: target,
      },
    };
  }

  const isWin = style.name === 'win32';
  const root = roots.find(
    (candidate) =>
      !(
        isWin &&
        (isUnsafeWinAnchorPath(candidate.configured) ||
          isUnsafeWinAnchorPath(candidate.real))
      ) &&
      !isFilesystemRootBody(candidate.configured, style) &&
      !isFilesystemRootBody(candidate.real, style) &&
      insideAnyRoot(target, [candidate.real], style),
  );
  if (root === undefined) {
    return {
      kind: 'aborted',
      aborted: {
        target,
        code: 'REVIEW_NOT_UNDER_ANY_ROOT',
        message: loc(
          locale,
          `安全复核失败 (目标不在任何 roots 之下): ${target}`,
          `Safety re-check failed (target outside roots): ${target}`,
        ),
        path: target,
      },
    };
  }
  return { kind: 'ok', root };
}

/**
 * 异步文件系统复核: 单轮并发实时 lstat `[根完整祖先链 + 根至目标父目录]`,
 * 严格按链序自浅向深裁决 (任一级检出非目录替换即返回 `aborted`; 消失或不可核验仅阻断本条 `failed`, `partialRisk: false`)。
 *
 * ### 数据流转示例
 * ```text
 * Input: target = '/w/apps/web/target', root = { configured: '/w', real: '/w', ancestorChain: ['/w'] }
 * 步骤 1: 拼接 headChain = ['/w'] 与 tailChain = ['/w/apps', '/w/apps/web'], 并发 lstat 全链 3 级 (不检末段本体)
 * 步骤 2: 自浅向深按索引扫描 findings:
 *   - 3 级均为真目录 -> Output: { kind: 'ok' } (放行进入删除/回收站)
 *   - 若 '/w' 检出符号链接 (i < headChain.length) -> Output: { kind: 'aborted', aborted: { code: 'REVIEW_HEAD_SYMLINK', ... } }
 *   - 若 '/w/apps' 被替换为软链 (i >= headChain.length) -> Output: { kind: 'aborted', aborted: { code: 'REVIEW_COMPONENT_REPLACED', ... } }
 *   - 若 '/w/apps/web' 报 ENOENT -> Output: { kind: 'failed', failure: { code: 'REVIEW_COMPONENT_VANISHED', partialRisk: false, ... } }
 * ```
 */
export async function reviewPathOnDisk(
  target: string,
  root: ReviewRoot,
  style: PathStyle,
  locale?: SweepLocale,
): Promise<PreRmReview> {
  const headChain = root.ancestorChain ?? rootAncestorChain(root, style);
  const tailChain = tailComponentChain(root.real, target, style);
  const fullChain =
    tailChain.length === 0 ? headChain : [...headChain, ...tailChain];
  const findings = await probeChainConcurrently(fullChain);

  for (let i = 0; i < findings.length; i += 1) {
    const finding = findings[i];
    if (finding === null || finding === undefined) continue;
    if (i < headChain.length) {
      if (finding.kind === 'unsafe') {
        const location =
          finding.path === root.configured
            ? root.configured
            : loc(
                locale,
                `${finding.path} (根: ${root.configured})`,
                `${finding.path} (root: ${root.configured})`,
              );
        return {
          kind: 'aborted',
          aborted: {
            target,
            code: 'REVIEW_HEAD_SYMLINK',
            message: loc(
              locale,
              `安全复核失败 (根被替换为符号链接): ${location}`,
              `Safety re-check failed (root replaced by symlink): ${location}`,
            ),
            path: finding.path,
          },
        };
      }
      return {
        kind: 'failed',
        failure: toReviewFailure(target, finding, locale),
      };
    }
    if (finding.kind === 'unsafe') {
      return {
        kind: 'aborted',
        aborted: {
          target,
          code: 'REVIEW_COMPONENT_REPLACED',
          message: loc(
            locale,
            `安全复核失败 (路径组件被替换): ${finding.path}`,
            `Safety re-check failed (path component replaced): ${finding.path}`,
          ),
          path: finding.path,
        },
      };
    }
    return {
      kind: 'failed',
      failure: toReviewFailure(target, finding, locale),
    };
  }

  return { kind: 'ok' };
}
