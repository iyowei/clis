/**
 * 台账与轮次检查点底层持久化存储 (~/tmp 按仓库哈希隔离, 带合法性校验与路径穿越防护)。
 */
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

import { sha256Short } from './fingerprint.ts';
import type { ExtractLedger, RoundCheckpoint } from './types.ts';

const VALID_ROUND_ID_RE = /^[a-zA-Z0-9._-]+$/;

export function resolveHomeTmpBase(repoRoot: string): string {
  const home = process.env.HOME?.trim() || process.env.USERPROFILE?.trim();
  if (!home) {
    throw new Error('无法定位用户 HOME 目录 (禁止使用系统级 /tmp)');
  }
  const repoHash = sha256Short(resolve(repoRoot), 10);
  return join(home, 'tmp', 'extract-shared-package', repoHash);
}

export function getLedgerPath(repoRoot: string): string {
  const override = process.env.EXTRACT_LEDGER_PATH;
  if (override !== undefined && override.trim() !== '') {
    return override.trim();
  }
  return join(resolveHomeTmpBase(repoRoot), 'ledger.json');
}

export function getLastScanPath(repoRoot: string): string {
  return join(resolveHomeTmpBase(repoRoot), 'last-scan.json');
}

export function loadLedger(repoRoot: string): ExtractLedger {
  const path = getLedgerPath(repoRoot);
  if (!existsSync(path)) {
    return { schemaVersion: 1, roundsExecuted: 0, records: [] };
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(readFileSync(path, 'utf8'));
  } catch (err) {
    throw new Error(
      `台账文件损坏 (${path}): ${err instanceof Error ? err.message : String(err)}, 请检查修复或删除该临时台账重建`,
    );
  }
  if (
    parsed === null ||
    typeof parsed !== 'object' ||
    !Array.isArray((parsed as ExtractLedger).records) ||
    typeof (parsed as ExtractLedger).roundsExecuted !== 'number'
  ) {
    throw new Error(
      `台账格式异常 (${path}): 缺少合法的 records 或 roundsExecuted 字段`,
    );
  }
  return parsed as ExtractLedger;
}

export function saveLedger(repoRoot: string, ledger: ExtractLedger): void {
  const path = getLedgerPath(repoRoot);
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, `${JSON.stringify(ledger, null, 2)}\n`, 'utf8');
}

export function checkpointFilePath(repoRoot: string, roundId: string): string {
  if (
    !VALID_ROUND_ID_RE.test(roundId) ||
    roundId === '.' ||
    roundId === '..' ||
    roundId.includes('..')
  ) {
    throw new Error(`非法轮次编号 (${roundId}): 仅允许字母、数字与 ._-`);
  }
  return join(resolveHomeTmpBase(repoRoot), 'rounds', `${roundId}.json`);
}

export function loadCheckpoint(
  repoRoot: string,
  roundId: string,
): RoundCheckpoint {
  const p = checkpointFilePath(repoRoot, roundId);
  if (!existsSync(p)) {
    throw new Error(`未找到轮次检查点: ${roundId}`);
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(readFileSync(p, 'utf8'));
  } catch (err) {
    throw new Error(
      `轮次检查点文件损坏 (${p}): ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (
    parsed === null ||
    typeof parsed !== 'object' ||
    !Array.isArray((parsed as RoundCheckpoint).backups) ||
    typeof (parsed as RoundCheckpoint).mode !== 'string'
  ) {
    throw new Error(`轮次检查点结构异常 (${p})`);
  }
  return parsed as RoundCheckpoint;
}

export function saveCheckpoint(checkpoint: RoundCheckpoint): void {
  writeFileSync(
    checkpointFilePath(checkpoint.repoRoot, checkpoint.roundId),
    `${JSON.stringify(checkpoint, null, 2)}\n`,
    'utf8',
  );
}
