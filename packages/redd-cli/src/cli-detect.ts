/**
 * redd CLI 无参清单智能探测与多候选交互选择器 (§4.4.3):
 * 精确 `redis.json` > 唯一 `redis-*.json` > 多候选交互选择 / `AMBIGUOUS_MANIFEST` > 空目录进向导。
 */
import { readFileSync } from 'node:fs';
import { stdin, stdout } from 'node:process';

import {
  type DetectedManifestCandidate,
  detectManifestsInDir,
} from '@iyowei/db-state';
import {
  ConfigError,
  deriveCompanionLockPath,
  readInstanceLock,
} from '@iyowei/redd';

import type { CliFlags } from './args.ts';
import { rt } from './i18n.ts';
import { selectOption } from './ui/index.ts';

export class CliAmbiguousManifestError extends Error {
  readonly code = 'AMBIGUOUS_MANIFEST';

  constructor(message: string) {
    super(message);
    this.name = 'CliAmbiguousManifestError';
  }
}

const describeCandidate = (
  c: DetectedManifestCandidate,
  locale: 'zh' | 'en',
): { badge?: string; hint?: string } => {
  let mode: string | undefined;
  let host: string | undefined;
  try {
    const parsed = JSON.parse(
      readFileSync(c.filePath, 'utf8').replace(/^\uFEFF/, ''),
    ) as Record<string, unknown>;
    if (typeof parsed.mode === 'string') mode = parsed.mode;
    if (Array.isArray(parsed.nodes) && parsed.nodes.length > 0) {
      const first = parsed.nodes[0] as Record<string, unknown>;
      if (typeof first.sshTarget === 'string') host = first.sshTarget;
      else if (typeof first.host === 'string') host = first.host;
    } else if (parsed.k8s && typeof parsed.k8s === 'object') {
      const ns = (parsed.k8s as Record<string, unknown>).namespace;
      if (typeof ns === 'string') host = `k8s/${ns}`;
    }
  } catch {
    // ignore malformed preview
  }
  let fp: string | undefined;
  try {
    const lock = readInstanceLock(deriveCompanionLockPath(c.filePath), locale);
    if (lock) fp = lock.fingerprint;
  } catch {
    // ignore invalid lock preview
  }
  const hintParts = [host, fp ? `fp=${fp}` : undefined].filter(Boolean);
  return {
    ...(mode ? { badge: mode } : {}),
    ...(hintParts.length > 0 ? { hint: hintParts.join(' · ') } : {}),
  };
};

const selectDetectedManifest = async (
  candidates: readonly DetectedManifestCandidate[],
  opts: CliFlags,
  locale: 'zh' | 'en',
): Promise<string> => {
  const isTty = Boolean(stdin.isTTY && stdout.isTTY);
  if (opts.json || !isTty) {
    const names = candidates.map((c) => c.fileName).join(', ');
    throw new CliAmbiguousManifestError(
      rt(
        `当前目录存在多份 Redis 清单 (${names}), 请显式指定文件名 (如 redd ${candidates[0]!.fileName})`,
        `Multiple Redis manifests found in current directory (${names}); pass an explicit file (e.g. 'redd ${candidates[0]!.fileName}')`,
      ),
    );
  }
  return selectOption<string>({
    label: rt(
      '当前目录存在多份 Redis 清单, 请选择本次要编译的清单:',
      'Multiple Redis manifests found. Select one to compile:',
    ),
    summaryLabel: rt('目标清单', 'Manifest'),
    options: candidates.map((c) => {
      const meta = describeCandidate(c, locale);
      return {
        label: c.fileName,
        ...(meta.badge ? { badge: meta.badge } : {}),
        ...(meta.hint ? { hint: meta.hint } : {}),
        value: c.filePath,
      };
    }),
  });
};

export const resolveZeroArgIntent = async (
  opts: CliFlags,
  localDir: string,
  locale: 'zh' | 'en',
): Promise<{
  useWizard: boolean;
  manifestPath?: string;
  matchedHint?: string;
}> => {
  const isTty = Boolean(stdin.isTTY && stdout.isTTY);
  if (opts.wizard) return { useWizard: true };
  if (opts.manifestPath !== undefined) return { useWizard: false };
  if (opts.globalOnly) {
    if (isTty && !opts.json) return { useWizard: true };
    throw new ConfigError(
      rt(
        '--global-only 在非交互或 --json 模式下须显式传入清单路径 (如 redd --global-only redis-shared.json)',
        "--global-only requires an explicit manifest path in non-interactive or --json mode (e.g. 'redd --global-only redis-shared.json')",
      ),
    );
  }

  const detected = detectManifestsInDir('redd', localDir);
  if (detected.kind === 'exact') {
    return { useWizard: false, manifestPath: detected.filePath };
  }
  if (detected.kind === 'single') {
    return {
      useWizard: false,
      manifestPath: detected.filePath,
      matchedHint: rt(
        `已自动匹配当前目录清单: ${detected.fileName}`,
        `Matched local manifest: ${detected.fileName}`,
      ),
    };
  }
  if (detected.kind === 'multiple') {
    const picked = await selectDetectedManifest(
      detected.candidates,
      opts,
      locale,
    );
    return { useWizard: false, manifestPath: picked };
  }
  if (isTty && !opts.json) return { useWizard: true };
  throw new ConfigError(
    rt(
      '当前目录未找到 redis.json 或 redis-*.json 清单; 请显式传入路径 (如 redd redis-shared.json) 或先运行 redd init',
      "No redis.json or redis-*.json manifest found in current directory; pass a manifest path or run 'redd init' first",
    ),
  );
};
