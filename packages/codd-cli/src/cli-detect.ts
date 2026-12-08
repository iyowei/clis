/**
 * codd CLI 无参清单智能探测与多候选交互选择器 (§4.4.3):
 * 精确 `mongodb.json` > 唯一 `mongodb-*.json` > 多候选交互选择 / `AMBIGUOUS_MANIFEST` > 空目录进向导。
 */
import { readFileSync } from 'node:fs';
import { stdin, stdout } from 'node:process';

import {
  ConfigError,
  deriveCompanionLockPath,
  readInstanceLock,
} from '@iyowei/codd';
import {
  type DetectedManifestCandidate,
  detectManifestsInDir,
} from '@iyowei/db-state';

import type { CliFlags } from './args.ts';
import { ct } from './i18n.ts';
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
      ct(
        `当前目录存在多份 MongoDB 清单 (${names}), 请显式指定文件名 (如 codd ${candidates[0]!.fileName})`,
        `Multiple MongoDB manifests found in current directory (${names}); pass an explicit file (e.g. 'codd ${candidates[0]!.fileName}')`,
      ),
    );
  }
  return selectOption<string>({
    label: ct(
      '当前目录存在多份 MongoDB 清单, 请选择本次要编译的清单:',
      'Multiple MongoDB manifests found. Select one to compile:',
    ),
    summaryLabel: ct('目标清单', 'Manifest'),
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
      ct(
        '--global-only 在非交互或 --json 模式下须显式传入清单路径 (如 codd --global-only mongodb-shared.json)',
        "--global-only requires an explicit manifest path in non-interactive or --json mode (e.g. 'codd --global-only mongodb-shared.json')",
      ),
    );
  }

  const detected = detectManifestsInDir('codd', localDir);
  if (detected.kind === 'exact') {
    return { useWizard: false, manifestPath: detected.filePath };
  }
  if (detected.kind === 'single') {
    return {
      useWizard: false,
      manifestPath: detected.filePath,
      matchedHint: ct(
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
    ct(
      '当前目录未找到 mongodb.json 或 mongodb-*.json 清单; 请显式传入路径 (如 codd mongodb-shared.json) 或先运行 codd init',
      "No mongodb.json or mongodb-*.json manifest found in current directory; pass a manifest path or run 'codd init' first",
    ),
  );
};
