/**
 * 清理批次跳过判定与文案集册 (纯函数, 零 IO, 对 `delete` 与 `trash` 动作统一生效)。
 * 上游: `sweep.ts` 与直接调用原语层的写侧调用方; 依赖 `classify.ts` (疑似安装树) 与 `guard.ts` (跨设备形态) 的上游判定结果。
 * 优先级与解阻通道 (互不通兑): 跨设备 (`on-path` 声明独立根 / `target-itself` 先卸载, 旗标放行不了,
 * 见 packages/sweep/docs/designs/deletion-guard.md「设备边界」) > 体积未测到 (`unmeasured`, 永不入批) >
 * 疑似安装树 (`suspect-install-tree`, 仅 `policy.releaseSuspects` 即 `--force` 放行; 多预设场景由上游仅对 `node` 预设置 `suspect`)。
 * 红线: 入参为领域型 `SkipCandidate` 而非渲染类型, 隔离写侧与展示层。
 */
import { type ClassifyOptions, classifyTarget } from './classify.ts';
import type { SkipReason } from './codes.ts';
import type { CrossDeviceKind } from './guard.ts';
import { type SweepLocale, loc } from './locale.ts';
import type {
  ScanHit,
  SizeResult,
  SkipBook,
  SkipCandidate,
  SkippedTarget,
  SweepPolicy,
} from './types.ts';

/** 疑似安装树被跳过时的行尾说明 (与普通删除失败区分: 这一条从未进入删除批次) */
function suspectHint(locale?: SweepLocale): string {
  return loc(
    locale,
    '已跳过 (加 --force 一并清理)',
    'Skipped (pass --force to include)',
  );
}

/**
 * 跨设备目标的逐形态文案 (标注 / 行尾说明 / 末行说明的括注)。
 * 两形态的解除路径不同, 故分列: 入口在根与目标之间时, 把该挂载点声明为独立根即放行;
 * 目标本体是挂载点时, 卷上的数据不在本目标的删除面内, 只能先卸载 (声明根无济于事)。
 * 路径与设备号一律不进文案 (对人无行动价值, 也避免把外部数据带进输出面)。
 */
const CROSS_DEVICE_NOTES_ZH: Record<CrossDeviceKind, string> = {
  'on-path': '跨设备: 根与目标之间有挂载点',
  'target-itself': '跨设备: 目标本体即挂载点',
};
const CROSS_DEVICE_NOTES_EN: Record<CrossDeviceKind, string> = {
  'on-path': 'Cross-device: mount point between root and target',
  'target-itself': 'Cross-device: target itself is a mount point',
};
const CROSS_DEVICE_HINTS_ZH: Record<CrossDeviceKind, string> = {
  'on-path': '已跳过 (把该挂载点声明为独立根即可清理)',
  'target-itself': '已跳过 (挂载点无法删除, 需先卸载该卷)',
};
const CROSS_DEVICE_HINTS_EN: Record<CrossDeviceKind, string> = {
  'on-path': 'Skipped (declare this mount point as a separate root to clean)',
  'target-itself':
    'Skipped (cannot remove a mount point; unmount the volume first)',
};
const CROSS_DEVICE_TRAILER_ACTIONS_ZH: Record<CrossDeviceKind, string> = {
  'on-path': '把根与目标之间的挂载点声明为独立根即可清理',
  'target-itself': '目标本体即挂载点, 需先卸载该卷',
};
const CROSS_DEVICE_TRAILER_ACTIONS_EN: Record<CrossDeviceKind, string> = {
  'on-path':
    'declare the mount point between root and target as a separate root to clean',
  'target-itself': 'target itself is a mount point; unmount the volume first',
};

/** 跨设备形态对应的清单行尾标注 */
export function crossDeviceNote(
  kind: CrossDeviceKind,
  locale?: SweepLocale,
): string {
  return locale === 'en'
    ? CROSS_DEVICE_NOTES_EN[kind]
    : CROSS_DEVICE_NOTES_ZH[kind];
}

function crossDeviceHint(kind: CrossDeviceKind, locale?: SweepLocale): string {
  return locale === 'en'
    ? CROSS_DEVICE_HINTS_EN[kind]
    : CROSS_DEVICE_HINTS_ZH[kind];
}

/**
 * 跳过原因的编码判定 (单源): null 即进批。
 * 判定顺序即优先级: 跨设备 (两类形态, 不受 policy 影响) → 体积未测到 → 疑似安装树
 * (仅 policy.releaseSuspects 放行); 同时命中时取更严的一侧, 与行尾/集册文案同源。
 */
export function skipReasonOf(
  entry: SkipCandidate,
  crossDevice: ReadonlyMap<string, CrossDeviceKind>,
  policy: SweepPolicy,
): SkipReason | null {
  const deviceKind = crossDevice.get(entry.target);
  if (deviceKind !== undefined) {
    return deviceKind === 'on-path'
      ? 'cross-device:on-path'
      : 'cross-device:target-itself';
  }
  if (entry.bytes === undefined) return 'unmeasured';
  if (entry.suspect && !policy.releaseSuspects) return 'suspect-install-tree';
  return null;
}

/**
 * 该条目是否因保守默认 (或未测到体积) 被排除出删除批。
 * `releaseSuspects` 只放行疑似安装树那一类; 跨设备两类一律排除 (解除路径是改配置或卸载, 不是旗标)。
 */
export function skipsBatch(
  entry: SkipCandidate,
  crossDevice: ReadonlyMap<string, CrossDeviceKind>,
  policy: SweepPolicy,
): boolean {
  return skipReasonOf(entry, crossDevice, policy) !== null;
}

/**
 * 候选构造器 (面向直接组合原语层的调用方): 将扫描命中 + 体积结果 + `classifyTarget` 组装为 `SkipCandidate[]`。
 * 与编排层 `sweep.ts` 对齐: 仅对 `node` 预设 (或未标注来源的传统命中) 启用疑似安装树语义闸,
 * 其余预设与自定义规则不误判为疑似安装树。
 * `size.gone` 里的目标若仍在 `hits` 中同样产出候选 (`bytes === undefined`), 天然被 `unmeasured` 挡下。
 */
export function toSkipCandidates(
  hits: readonly ScanHit[],
  size: SizeResult,
  options?: ClassifyOptions,
): SkipCandidate[] {
  const bytesOf = new Map(
    size.entries.map((entry): [string, number] => [entry.target, entry.bytes]),
  );
  const reasonOf = new Map(
    size.unmeasured.map((item): [string, string] => [item.target, item.reason]),
  );
  return hits.map((hit) => {
    const isNodePreset =
      hit.source === undefined ||
      (hit.source.kind === 'preset' && hit.source.name === 'node');
    const suspect = isNodePreset
      ? classifyTarget(hit.target, options).kind === 'suspect-install-tree'
      : false;
    return {
      target: hit.target,
      bytes: bytesOf.get(hit.target),
      unmeasuredReason:
        bytesOf.get(hit.target) === undefined
          ? reasonOf.get(hit.target)
          : undefined,
      suspect,
    };
  });
}

/** 删除批次: 测到体积且未被保守默认挡下的目标 (保清单顺序) */
export function deletionBatch(
  entries: SkipCandidate[],
  crossDevice: ReadonlyMap<string, CrossDeviceKind>,
  policy: SweepPolicy,
): string[] {
  return entries
    .filter((entry) => !skipsBatch(entry, crossDevice, policy))
    .map((entry) => entry.target);
}

/**
 * 条目的人话说明 (单源): 跨设备与疑似取本模块既有文案常量;
 * 未测到体积的取「体积统计失败: <原因>」, 与 CLI 现行行尾注记同源。
 */
function noteOf(
  entry: SkipCandidate,
  reason: SkipReason,
  locale?: SweepLocale,
): string {
  if (reason === 'suspect-install-tree') return suspectHint(locale);
  if (reason === 'unmeasured') {
    const detail =
      entry.unmeasuredReason ?? loc(locale, '原因未知', 'unknown reason');
    return loc(
      locale,
      `体积统计失败: ${detail}`,
      `Size check failed: ${detail}`,
    );
  }
  return crossDeviceHint(
    reason === 'cross-device:on-path' ? 'on-path' : 'target-itself',
    locale,
  );
}

/** 集册跳过类目标: 计数按清单上的标记行数 (与是否测得体积无关), 说明索引只收测得体积的条目 */
export function collectSkips(
  entries: SkipCandidate[],
  crossDevice: ReadonlyMap<string, CrossDeviceKind>,
  policy: SweepPolicy,
  locale?: SweepLocale,
): SkipBook {
  const suspectSkipped = policy.releaseSuspects
    ? []
    : entries.filter((entry) => entry.suspect);
  const deviceSkipped = entries.filter((entry) =>
    crossDevice.has(entry.target),
  );

  const suspectCount = suspectSkipped.length;
  const trailer = [
    ...(suspectCount > 0
      ? [
          loc(
            locale,
            `疑似安装树 ${suspectCount} 处默认跳过 (加 --force 一并清理)`,
            `${suspectCount} suspect install ${suspectCount === 1 ? 'tree' : 'trees'} skipped by default (pass --force to include)`,
          ),
        ]
      : []),
    ...(['on-path', 'target-itself'] as const).flatMap((kind) => {
      const count = deviceSkipped.filter(
        (entry) => crossDevice.get(entry.target) === kind,
      ).length;
      return count === 0
        ? []
        : [
            loc(
              locale,
              `跨设备目标 ${count} 处默认跳过 (${CROSS_DEVICE_TRAILER_ACTIONS_ZH[kind]})`,
              `${count} cross-device ${count === 1 ? 'target' : 'targets'} skipped by default (${CROSS_DEVICE_TRAILER_ACTIONS_EN[kind]})`,
            ),
          ];
    }),
  ];

  // 两类同时命中时设备说明后写入胜出: --force 放行不了它, 提示取更严的一侧 (行尾 note 两类理由均在)
  const hints = new Map<string, string>();
  const susHint = suspectHint(locale);
  for (const entry of suspectSkipped) {
    if (entry.bytes !== undefined) hints.set(entry.target, susHint);
  }
  for (const entry of deviceSkipped) {
    const kind = crossDevice.get(entry.target);
    if (entry.bytes !== undefined && kind !== undefined) {
      hints.set(entry.target, crossDeviceHint(kind, locale));
    }
  }

  // 码话合一集册 (与 plan.skipped 同源同值): 含未测到条目 (它们同属批次外目标)
  const book: SkippedTarget[] = [];
  for (const entry of entries) {
    const reason = skipReasonOf(entry, crossDevice, policy);
    if (reason === null) continue;
    book.push({
      target: entry.target,
      reason,
      note: noteOf(entry, reason, locale),
    });
  }

  return { entries: book, trailer, hints };
}
