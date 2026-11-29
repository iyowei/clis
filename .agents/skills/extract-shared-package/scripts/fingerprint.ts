/**
 * 代码片段副作用归类与 α-归一化 Shingle 指纹生成 (并透出 rust-readiness 评估器以保持向后兼容)。
 */
import { createHash } from 'node:crypto';

import { type ScannedToken, tokenizeSource } from './lexer.ts';
import type { SideEffectTag } from './types.ts';

export {
  evaluateRustReadiness,
  evaluateTypeRustReadiness,
} from './rust-readiness.ts';

const FS_IDENT_MARKERS: ReadonlySet<string> = new Set([
  'readFileSync',
  'writeFileSync',
  'mkdirSync',
  'rmSync',
  'readdirSync',
  'statSync',
  'lstatSync',
  'existsSync',
  'copyFileSync',
  'renameSync',
]);

const PROCESS_IDENT_MARKERS: ReadonlySet<string> = new Set([
  'spawnSync',
  'execSync',
  'execFileSync',
]);

const TTY_IDENT_MARKERS: ReadonlySet<string> = new Set(['isTTY', 'setRawMode']);

const PROCESS_TTY_PROPS: ReadonlySet<string> = new Set([
  'stdin',
  'stdout',
  'stderr',
]);

export function sha256Short(text: string, len = 12): string {
  return createHash('sha256').update(text).digest('hex').slice(0, len);
}

/** 扫描代码块宿主副作用标签 (基于词法 token 与内置模块, 免疫注释/字符串/子串误报) */
export function detectSideEffects(
  text: string,
  builtins: readonly string[],
  preTokens?: readonly ScannedToken[],
): SideEffectTag[] {
  const tags = new Set<SideEffectTag>();
  for (const b of builtins) {
    if (b === 'node:fs' || b.startsWith('node:fs/')) tags.add('fs');
    else if (
      b === 'node:child_process' ||
      b === 'node:worker_threads' ||
      b === 'node:cluster'
    ) {
      tags.add('process');
    } else if (
      b === 'node:readline' ||
      b.startsWith('node:readline/') ||
      b === 'node:tty'
    ) {
      tags.add('tty');
    } else if (
      b === 'node:http' ||
      b === 'node:https' ||
      b === 'node:http2' ||
      b === 'node:net' ||
      b === 'node:tls' ||
      b === 'node:dgram' ||
      b === 'node:dns'
    ) {
      tags.add('network');
    }
  }

  const tokens = preTokens ?? tokenizeSource(text);
  for (let i = 0; i < tokens.length; i += 1) {
    const tok = tokens[i]!;
    if (tok.kind !== 'ident') continue;
    const prev = tokens[i - 1];
    const next = tokens[i + 1];
    const member =
      next?.kind === 'punct' && (next.value === '.' || next.value === '?.')
        ? tokens[i + 2]
        : undefined;
    const isPropAccess = prev?.value === '.' || prev?.value === '?.';

    if (FS_IDENT_MARKERS.has(tok.value)) {
      tags.add('fs');
    } else if (
      tok.value === 'Bun' &&
      (member?.value === 'file' || member?.value === 'write')
    ) {
      tags.add('fs');
    } else if (
      PROCESS_IDENT_MARKERS.has(tok.value) ||
      (tok.value === 'spawn' && !isPropAccess) ||
      (tok.value === 'Bun' &&
        (member?.value === 'spawn' || member?.value === 'spawnSync')) ||
      (tok.value === 'process' &&
        (member?.value === 'exit' || member?.value === 'kill'))
    ) {
      tags.add('process');
    } else if (
      TTY_IDENT_MARKERS.has(tok.value) ||
      (tok.value === 'process' &&
        member !== undefined &&
        PROCESS_TTY_PROPS.has(member.value))
    ) {
      tags.add('tty');
    } else if (
      (tok.value === 'process' || tok.value === 'Bun') &&
      member?.value === 'env'
    ) {
      tags.add('env');
    } else if (
      tok.value === 'WebSocket' ||
      (tok.value === 'fetch' &&
        (!isPropAccess || tokens[i - 2]?.value === 'globalThis'))
    ) {
      tags.add('network');
    }
  }

  if (tags.size === 0) tags.add('pure');
  return [...tags].sort();
}

/** 对 Token 切片执行 α-归一化并生成 5-gram Shingle 集合 */
export function buildNormalizedShingles(tokens: readonly ScannedToken[]): {
  normalizedDigest: string;
  shingles: string[];
} {
  const norm: string[] = [];
  for (let i = 0; i < tokens.length; i += 1) {
    const tok = tokens[i]!;
    const prev = tokens[i - 1];
    if (tok.kind === 'string' || tok.kind === 'regex') norm.push('$STR');
    else if (tok.kind === 'number') norm.push('$NUM');
    else if (tok.kind === 'ident') {
      norm.push(
        prev?.value === '.' || prev?.value === '?.' ? tok.value : '$ID',
      );
    } else norm.push(tok.value);
  }

  const joined = norm.join(' ');
  const normalizedDigest = sha256Short(joined);
  const shingleSet = new Set<string>();
  const windowSize = 5;
  if (norm.length <= windowSize) {
    if (norm.length > 0) shingleSet.add(sha256Short(joined, 8));
  } else {
    for (let i = 0; i <= norm.length - windowSize; i += 1) {
      shingleSet.add(sha256Short(norm.slice(i, i + windowSize).join(' '), 8));
    }
  }

  return { normalizedDigest, shingles: [...shingleSet].sort() };
}
