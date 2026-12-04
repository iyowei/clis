/**
 * 跨平台测试生命周期钩子、git 临时仓库、多子进程与真机 COM 测试超时扫描原语
 * (由 `lint-cross-platform.ts` 调用)。
 */
export interface HookTimeoutFinding {
  rule: 'test-hook-timeout' | 'test-subprocess-timeout';
  file: string;
  line: number;
  message: string;
}

export interface HookTimeoutScanInput {
  relFile: string;
  content: string;
  lines: readonly string[];
  stripLineComment: (line: string) => string;
  stripQuotedStrings: (line: string) => string;
  iterateCodeLines: (
    lines: readonly string[],
    visit: (idx: number, raw: string) => void,
  ) => void;
  hasRuleIgnore: (
    lines: readonly string[],
    idx: number,
    rule: 'test-hook-timeout' | 'test-subprocess-timeout',
  ) => boolean;
}

interface ScannedCall {
  codeBodyText: string;
  lastArgText: string;
}

const HOOK_CALL_RE = /\b(beforeEach|afterEach|beforeAll|afterAll)\s*\(/;
const TEST_CALL_RE =
  /\btest(?:\.(?:if|skipIf|only|todo|concurrent|each)\s*\([^)]*\))?\s*\(/;
const HOOK_IO_RE =
  /\b(?:rmSync|rm|rmdirSync|rmdir|mkdirSync|mkdir|writeFileSync|writeFile|cleanup|detachWithRetry|makeWorkspace|spawnSync|execFileSync|spawn|hdiutil)\b/;
const GIT_FIXTURE_RE = /\bmakeTempRepo\s*\(/;
const E2E_RUNCLI_IMPORT_RE =
  /import\s*\{[^}]*\brunCli\b[^}]*\}\s*from\s*['"][^'"]*e2e\.fixtures[^'"]*['"]/;
const REAL_SUBPROCESS_RE =
  /\b(?:spawnSync|execFileSync|runAsync|runPty\w*)\s*\(/g;
const REAL_SUBPROCESS_WITH_RUNCLI_RE =
  /\b(?:spawnSync|execFileSync|runAsync|runPty\w*|runCli)\s*\(/g;
const REAL_SUBPROCESS_TEST_RE =
  /\b(?:spawnSync|execFileSync|runAsync|runPty\w*)\s*\(/;
const WIN_TRASH_CALL_RE = /\bmoveToTrash\s*\(/;
const EXTENDED_TEST_TIMEOUT_RE =
  /,\s*(?:1\d_?000|[2-9]\d_?000|[1-6]\d\d_?000|[A-Z0-9_]*TIMEOUT[A-Z0-9_]*)\s*,?\s*\)/;
const HEAVY_FIXTURE_RE = /\b(?:makeWideTree|hdiutil)\b/;

function sliceBetween(
  lines: readonly string[],
  startLine: number,
  startCol: number,
  endLine: number,
  endCol: number,
  stripLineComment: (line: string) => string,
): string {
  const slice = lines.slice(startLine, endLine + 1);
  slice[0] = slice[0]!.slice(startCol);
  const last = slice.length - 1;
  const trimmedEnd =
    startLine === endLine ? endCol - startCol : Math.max(0, endCol);
  slice[last] = slice[last]!.slice(0, Math.max(0, trimmedEnd));
  return slice
    .map((line) => stripLineComment(line))
    .join('\n')
    .replace(/,\s*$/, '')
    .trim();
}

function findLastNonEmptyArg(
  lines: readonly string[],
  commas: ReadonlyArray<{ line: number; col: number }>,
  closeLine: number,
  closeCol: number,
  stripLineComment: (line: string) => string,
): string {
  // 跳过 Prettier 尾逗号 `, )` 造成的末尾空切片, 确保准确提取 timeout 参数
  for (let idx = commas.length - 1; idx >= 0; idx -= 1) {
    const start = commas[idx]!;
    const endLine =
      idx === commas.length - 1 ? closeLine : commas[idx + 1]!.line;
    const endCol = idx === commas.length - 1 ? closeCol : commas[idx + 1]!.col;
    const text = sliceBetween(
      lines,
      start.line,
      start.col + 1,
      endLine,
      endCol,
      stripLineComment,
    );
    if (text !== '') return text;
  }
  return '';
}

function scanCall(
  lines: readonly string[],
  startIdx: number,
  openCol: number,
  stripLineComment: (line: string) => string,
  stripQuotedStrings: (line: string) => string,
): ScannedCall {
  let depth = 0;
  const commas: Array<{ line: number; col: number }> = [];
  const rawParts: string[] = [];
  const codeParts: string[] = [];

  for (let j = startIdx; j < lines.length; j += 1) {
    const rawNoComment = stripLineComment(lines[j]!);
    const clean = stripQuotedStrings(rawNoComment);
    const colStart = j === startIdx ? openCol : 0;
    rawParts.push(rawNoComment.slice(colStart));
    codeParts.push(clean.slice(colStart));
    for (let k = colStart; k < clean.length; k += 1) {
      const ch = clean[k]!;
      if (ch === '(') depth += 1;
      else if (ch === ',' && depth === 1) commas.push({ line: j, col: k });
      else if (ch === ')') {
        depth -= 1;
        if (depth === 0) {
          return {
            codeBodyText: codeParts.join('\n'),
            lastArgText: findLastNonEmptyArg(
              lines,
              commas,
              j,
              k,
              stripLineComment,
            ),
          };
        }
      }
    }
  }
  return {
    codeBodyText: codeParts.join('\n'),
    lastArgText: '',
  };
}

function meetsTimeoutFloor(argText: string, minMs: number): boolean {
  const trimmed = argText.trim();
  if (/^[A-Z0-9_]*TIMEOUT[A-Z0-9_]*$/i.test(trimmed)) return true;
  return (
    /^\d[\d_]*$/.test(trimmed) && Number(trimmed.replaceAll('_', '')) >= minMs
  );
}

function scanHeavyTestTimeouts(
  input: HookTimeoutScanInput,
  findings: HookTimeoutFinding[],
): void {
  const {
    relFile,
    content,
    lines,
    stripLineComment,
    stripQuotedStrings,
    iterateCodeLines,
    hasRuleIgnore,
  } = input;

  const hasE2eRunCli = E2E_RUNCLI_IMPORT_RE.test(content);
  if (
    !GIT_FIXTURE_RE.test(content) &&
    !REAL_SUBPROCESS_TEST_RE.test(content) &&
    !hasE2eRunCli &&
    !WIN_TRASH_CALL_RE.test(content)
  ) {
    return;
  }

  iterateCodeLines(lines, (i, raw) => {
    const lineNoComment = stripLineComment(raw);
    const clean = stripQuotedStrings(lineNoComment);
    const match = clean.match(TEST_CALL_RE);
    if (match === null || hasRuleIgnore(lines, i, 'test-subprocess-timeout')) {
      return;
    }
    const openCol = match.index! + match[0].length - 1;
    const call = scanCall(
      lines,
      i,
      openCol,
      stripLineComment,
      stripQuotedStrings,
    );

    // 1. Windows 真机 PowerShell + COM 回收站测试在冷 VM 下单次可达 15~25s, 须显式 >= 60_000ms
    const isWin32Test =
      /\bwin32\b/.test(lineNoComment) || /\bwin32\b/.test(call.codeBodyText);
    if (
      isWin32Test &&
      WIN_TRASH_CALL_RE.test(call.codeBodyText) &&
      !/\bexecFile\s*:/.test(call.codeBodyText) &&
      !meetsTimeoutFloor(call.lastArgText, 60_000)
    ) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message:
          'Windows 真机 PowerShell 回收站测试在冷启动 CI 虚拟机易超 30s, 须显式传入 >= 60_000ms 超时参数',
      });
      return;
    }

    // 2. git temp repo 测试在 Windows / ARM 并发下易超 Bun 5s 默认超时
    if (
      GIT_FIXTURE_RE.test(call.codeBodyText) &&
      !meetsTimeoutFloor(call.lastArgText, 10_000)
    ) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message:
          '包含 makeTempRepo (git init/commit) 的测试须显式传入 >= 10_000ms 超时参数 (防 Windows/ARM 并发下命中 Bun 5s 默认超时)',
      });
      return;
    }

    // 3. 单条测试内多次 (>= 3) 拉起真实外部子进程易在 ARM / 并发 CI VM 下命中 Bun 5s 默认超时
    const subprocRe = hasE2eRunCli
      ? REAL_SUBPROCESS_WITH_RUNCLI_RE
      : REAL_SUBPROCESS_RE;
    const subprocCount = (call.codeBodyText.match(subprocRe) ?? []).length;
    if (subprocCount >= 3 && !meetsTimeoutFloor(call.lastArgText, 15_000)) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message: `单条测试调用了 ${String(subprocCount)} 次外部子进程且未设 >= 15_000ms 扩展超时, 在 ARM / 并发 CI VM 下易超 Bun 5s 默认超时`,
      });
    }
  });
}

/** 扫描单测文件内的生命周期钩子、重夹具与多子进程测试超时 */
export function scanTestHookAndFixtureTimeouts(
  input: HookTimeoutScanInput,
): HookTimeoutFinding[] {
  const {
    relFile,
    content,
    lines,
    stripLineComment,
    stripQuotedStrings,
    iterateCodeLines,
    hasRuleIgnore,
  } = input;
  const findings: HookTimeoutFinding[] = [];

  scanHeavyTestTimeouts(input, findings);

  if (
    !EXTENDED_TEST_TIMEOUT_RE.test(content) &&
    !HEAVY_FIXTURE_RE.test(content)
  ) {
    return findings;
  }

  iterateCodeLines(lines, (i, raw) => {
    const clean = stripQuotedStrings(stripLineComment(raw));
    const match = clean.match(HOOK_CALL_RE);
    if (match === null || hasRuleIgnore(lines, i, 'test-hook-timeout')) return;
    const openCol = match.index! + match[1]!.length;
    const { codeBodyText, lastArgText } = scanCall(
      lines,
      i,
      openCol,
      stripLineComment,
      stripQuotedStrings,
    );
    if (!HOOK_IO_RE.test(codeBodyText)) return;
    if (!meetsTimeoutFloor(lastArgText, 10_000)) {
      findings.push({
        rule: 'test-hook-timeout',
        file: relFile,
        line: i + 1,
        message: `${match[1]} 执行文件系统清理/子进程操作且所在测试含扩展超时或重夹具, 须显式传入 >= 10_000ms 超时参数 (防 CI 并发下命中 Bun 5s 默认钩子超时)`,
      });
    }
  });

  return findings;
}
