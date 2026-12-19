/**
 * 跨平台测试确定性静态扫描原语 (由 `lint-cross-platform.ts` 调用):
 * - 固定小整数 `--runtime-pid` (macOS/CI runner 上可能真实存在该 PID);
 * - 测试夹具 `#!/bin/sh` 脚本裸 `shift` (dash 空参数退出码 2);
 * - `mkdtemp` 真实临时目录调用磁盘 API 硬编码 `POSIX_STYLE` (Windows 路径风格失配)。
 */

/** 提取 JS 源码中的字符串字面量原始内容与起始偏移 (跳过行/块注释) */
function collectStringLiterals(
  content: string,
): Array<{ start: number; raw: string }> {
  const out: Array<{ start: number; raw: string }> = [];
  let i = 0;
  while (i < content.length) {
    const ch = content[i]!;
    if (ch === '/' && content[i + 1] === '/') {
      const nl = content.indexOf('\n', i + 2);
      i = nl === -1 ? content.length : nl + 1;
      continue;
    }
    if (ch === '/' && content[i + 1] === '*') {
      const end = content.indexOf('*/', i + 2);
      i = end === -1 ? content.length : end + 2;
      continue;
    }
    if (ch === "'" || ch === '"' || ch === '`') {
      const quote = ch;
      const start = i + 1;
      let j = start;
      while (j < content.length) {
        const c = content[j]!;
        if (c === '\\') {
          j += 2;
          continue;
        }
        if (c === quote) break;
        if (quote !== '`' && c === '\n') break;
        j += 1;
      }
      out.push({ start, raw: content.slice(start, j) });
      i = j + 1;
      continue;
    }
    i += 1;
  }
  return out;
}

const SHELL_GUARD_RE = /\$#|\$(?:\{[^}]*\b1\b[^}]*\}|[1-9]\b)/;
const SHELL_BARE_SHIFT_RE = /(?:^|[\s;&|(])shift\b(?!\s+\d)/;

/** 判断单行 shell 脚本是否存在未经条件守卫的裸 shift (dash 下空参数会退出码 2) */
function shellLineHasNakedShift(
  shellLines: readonly string[],
  lineIdx: number,
): boolean {
  const line = shellLines[lineIdx] ?? '';
  const trimmed = line.trim();
  if (trimmed === '' || trimmed.startsWith('#')) return false;
  const segments = line.split(';');
  for (let s = 0; s < segments.length; s += 1) {
    const segment = segments[s]!;
    const match = SHELL_BARE_SHIFT_RE.exec(segment);
    if (match === null) continue;
    const beforeShift = segment.slice(0, match.index);
    const segTrim = segment.trim();
    const needsPrev = /^(?:then|do)\b/.test(segTrim);
    const prevSegment = s > 0 ? segments[s - 1]! : '';
    const prevLine =
      s === 0 && lineIdx > 0 ? (shellLines[lineIdx - 1] ?? '') : '';
    const guardText = needsPrev
      ? `${prevSegment}\n${prevLine}\n${beforeShift}`
      : beforeShift;
    if (!SHELL_GUARD_RE.test(guardText)) return true;
  }
  return false;
}

/** 扫描源码中 #!/bin/sh 脚本字符串，返回裸 shift 所在的 JS 源码行索引集合 */
export function findNakedShiftLines(content: string): Set<number> {
  const result = new Set<number>();
  if (!content.includes('#!/bin/sh')) return result;
  const lineAt = (offset: number): number => {
    let line = 0;
    for (let i = 0; i < offset && i < content.length; i += 1) {
      if (content[i] === '\n') line += 1;
    }
    return line;
  };
  for (const literal of collectStringLiterals(content)) {
    if (!literal.raw.includes('#!/bin/sh')) continue;
    const baseLine = lineAt(literal.start);
    const shellLines: Array<{ text: string; extraLines: number }> = [];
    let current = '';
    let currentExtra = 0;
    let rawNewlines = 0;
    for (let i = 0; i < literal.raw.length; i += 1) {
      const ch = literal.raw[i]!;
      if (ch === '\\' && literal.raw[i + 1] === 'n') {
        shellLines.push({ text: current, extraLines: currentExtra });
        current = '';
        currentExtra = rawNewlines;
        i += 1;
        continue;
      }
      if (ch === '\n') {
        shellLines.push({ text: current, extraLines: currentExtra });
        current = '';
        rawNewlines += 1;
        currentExtra = rawNewlines;
        continue;
      }
      if (ch !== '\r') current += ch;
    }
    shellLines.push({ text: current, extraLines: currentExtra });
    const texts = shellLines.map((item) => item.text);
    for (let k = 0; k < texts.length; k += 1) {
      if (shellLineHasNakedShift(texts, k)) {
        result.add(baseLine + (shellLines[k]?.extraLines ?? 0));
      }
    }
  }
  return result;
}

/** 从 --runtime-pid 附近提取固定小整数 PID; 无则返回 null */
export function detectRuntimeFixedPid(
  lines: readonly string[],
  idx: number,
  stripLineComment: (line: string) => string,
): string | null {
  const current = lines[idx] ?? '';
  if (!/--runtime-pid\b/.test(stripLineComment(current))) return null;
  const pidWindow = lines
    .slice(idx, Math.min(lines.length, idx + 4))
    .map((line) => stripLineComment(line))
    .join('\n');
  const pidMatch =
    /['"]--runtime-pid['"][^;\]]*?['"](\d+)['"]/.exec(pidWindow) ??
    /--runtime-pid=(\d+)/.exec(pidWindow);
  if (pidMatch === null) return null;
  const pid = Number(pidMatch[1]);
  return Number.isFinite(pid) && pid < 1_000_000 ? pidMatch[1]! : null;
}

/** 判断当前行是否对 mkdtemp 真实临时目录调磁盘 API 时硬编码 POSIX_STYLE */
export function isPosixStyleOnRealTempMutation(
  lines: readonly string[],
  idx: number,
  codeNoComment: string,
  fileUsesMkdtemp: boolean,
): boolean {
  if (!fileUsesMkdtemp) return false;
  if (!/\b(?:style|pathStyle)\s*:\s*POSIX_STYLE\b/.test(codeNoComment)) {
    return false;
  }
  const callWin = lines
    .slice(Math.max(0, idx - 12), Math.min(lines.length, idx + 1))
    .join('\n');
  return /\b(?:removeTargets|validateTargets|resolveTargetRootSync)\s*\(/.test(
    callWin,
  );
}
