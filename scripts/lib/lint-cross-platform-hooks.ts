/**
 * 跨平台测试生命周期钩子与 git 临时仓库夹具超时扫描原语 (由 `lint-cross-platform.ts` 调用)。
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

const HOOK_CALL_RE = /\b(beforeEach|afterEach|beforeAll|afterAll)\s*\(/;
const TEST_CALL_RE =
  /\btest(?:\.(?:skipIf|only|todo|concurrent|each)\s*\([^)]*\))?\s*\(/;
const HOOK_IO_RE =
  /\b(?:rmSync|rm|rmdirSync|rmdir|mkdirSync|mkdir|writeFileSync|writeFile|cleanup|detachWithRetry|makeWorkspace|spawnSync|execFileSync|spawn|hdiutil)\b/;
const GIT_FIXTURE_RE = /\bmakeTempRepo\s*\(/;
const EXTENDED_TEST_TIMEOUT_RE =
  /,\s*(?:1\d_?000|[2-9]\d_?000|[1-6]\d\d_?000|[A-Z0-9_]*TIMEOUT[A-Z0-9_]*)\s*,?\s*\)/;
const HEAVY_FIXTURE_RE = /\b(?:makeWideTree|hdiutil)\b/;

function sliceCallArg(
  lines: readonly string[],
  comma: { line: number; col: number },
  endLine: number,
  closeCol: number,
  stripLineComment: (line: string) => string,
): string {
  const slice = lines.slice(comma.line, endLine + 1);
  slice[0] = slice[0]!.slice(comma.col + 1);
  const last = slice.length - 1;
  const endTrim = comma.line === endLine ? closeCol - comma.col - 1 : closeCol;
  slice[last] = slice[last]!.slice(0, Math.max(0, endTrim));
  return slice
    .map((line) => stripLineComment(line))
    .join('\n')
    .replace(/,\s*$/, '')
    .trim();
}

function scanCall(
  lines: readonly string[],
  startIdx: number,
  openCol: number,
  stripLineComment: (line: string) => string,
  stripQuotedStrings: (line: string) => string,
): { bodyText: string; arg2Text: string; lastArgText: string } {
  let depth = 0;
  let commaAt: { line: number; col: number } | null = null;
  let lastCommaAt: { line: number; col: number } | null = null;
  const parts: string[] = [];

  for (let j = startIdx; j < lines.length; j += 1) {
    const clean = stripQuotedStrings(stripLineComment(lines[j]!));
    const colStart = j === startIdx ? openCol : 0;
    parts.push(clean.slice(colStart));
    for (let k = colStart; k < clean.length; k += 1) {
      const ch = clean[k]!;
      if (ch === '(') depth += 1;
      else if (ch === ',' && depth === 1) {
        if (commaAt === null) commaAt = { line: j, col: k };
        lastCommaAt = { line: j, col: k };
      } else if (ch === ')') {
        depth -= 1;
        if (depth === 0) {
          return {
            bodyText: parts.join('\n'),
            arg2Text:
              commaAt === null
                ? ''
                : sliceCallArg(lines, commaAt, j, k, stripLineComment),
            lastArgText:
              lastCommaAt === null
                ? ''
                : sliceCallArg(lines, lastCommaAt, j, k, stripLineComment),
          };
        }
      }
    }
  }
  return { bodyText: parts.join('\n'), arg2Text: '', lastArgText: '' };
}

function isValidExtendedTimeoutArg(argText: string): boolean {
  const trimmed = argText.trim();
  if (/^[A-Z0-9_]*TIMEOUT[A-Z0-9_]*$/i.test(trimmed)) return true;
  return (
    /^\d[\d_]*$/.test(trimmed) && Number(trimmed.replaceAll('_', '')) >= 10_000
  );
}

/** 扫描单测文件内的生命周期钩子与 git 临时仓库测试超时 */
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

  if (GIT_FIXTURE_RE.test(content)) {
    iterateCodeLines(lines, (i, raw) => {
      const clean = stripQuotedStrings(stripLineComment(raw));
      const match = clean.match(TEST_CALL_RE);
      if (match === null || hasRuleIgnore(lines, i, 'test-subprocess-timeout'))
        return;
      const openCol = match.index! + match[0].length - 1;
      const { bodyText, lastArgText } = scanCall(
        lines,
        i,
        openCol,
        stripLineComment,
        stripQuotedStrings,
      );
      if (!GIT_FIXTURE_RE.test(bodyText)) return;
      if (!isValidExtendedTimeoutArg(lastArgText)) {
        findings.push({
          rule: 'test-subprocess-timeout',
          file: relFile,
          line: i + 1,
          message:
            '包含 makeTempRepo (git init/commit) 的测试须显式传入 >= 10_000ms 超时参数 (防 Windows/ARM 并发下命中 Bun 5s 默认超时)',
        });
      }
    });
  }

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
    const { bodyText, arg2Text } = scanCall(
      lines,
      i,
      openCol,
      stripLineComment,
      stripQuotedStrings,
    );
    if (!HOOK_IO_RE.test(bodyText)) return;
    const validTimeout =
      /TIMEOUT/i.test(arg2Text) ||
      (/^\d[\d_]*$/.test(arg2Text) &&
        Number(arg2Text.replaceAll('_', '')) >= 10_000);
    if (!validTimeout) {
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
