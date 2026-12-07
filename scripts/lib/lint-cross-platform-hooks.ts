/**
 * 跨平台测试生命周期钩子、git 临时仓库、多子进程与真机 COM 测试超时扫描原语
 * (由 `lint-cross-platform.ts` 调用)。
 */
import {
  type IterateCodeLines,
  collectLocalSubprocessHelpers,
  hasSubprocessInsideLoop,
  maskLiteralsKeepCols,
  scanCall,
} from './lint-cross-platform-scan.ts';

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
  iterateCodeLines: IterateCodeLines;
  hasRuleIgnore: (
    lines: readonly string[],
    idx: number,
    rule: 'test-hook-timeout' | 'test-subprocess-timeout',
  ) => boolean;
}

const HOOK_CALL_RE = /\b(beforeEach|afterEach|beforeAll|afterAll)\s*\(/;
const TEST_CALL_RE =
  /\btest(?:\.(?:if|skipIf|only|todo|concurrent|each)\s*\([^)]*\))?\s*\(/;
const HOOK_IO_RE =
  /\b(?:rmSync|rm|rmdirSync|rmdir|mkdirSync|mkdir|writeFileSync|writeFile|cleanup|detachWithRetry|makeWorkspace|spawnSync|execFileSync|spawn|hdiutil)\b/;
const GIT_FIXTURE_RE = /\bmakeTempRepo\s*\(/;
const E2E_RUNCLI_IMPORT_RE =
  /import\s*\{[^}]*\brunCli\b[^}]*\}\s*from\s*['"][^'"]*e2e\.fixtures[^'"]*['"]/;
const CHILD_PROCESS_SPAWN_IMPORT_RE =
  /import\s*\{[^}]*\bspawn\b[^}]*\}\s*from\s*['"]node:child_process['"]/;
const REAL_SUBPROCESS_TEST_RE =
  /(?:\b(?:spawnSync|execFileSync|runAsync|runPty\w*)|\bBun\.spawn)\s*\(/;
const WIN_TRASH_CALL_RE = /\bmoveToTrash\s*\(/;
const EXTENDED_TEST_TIMEOUT_RE =
  /,\s*(?:1\d_?000|[2-9]\d_?000|[1-6]\d\d_?000|[A-Z0-9_]*TIMEOUT[A-Z0-9_]*)\s*,?\s*\)/;
const HEAVY_FIXTURE_RE = /\b(?:makeWideTree|hdiutil)\b/;
const INNER_TIMEOUT_OPT_RE = /\b(?:timeout|timeoutMs)\s*:\s*(\d[\d_]*)\b/g;

function meetsTimeoutFloor(argText: string, minMs: number): boolean {
  const trimmed = argText.trim();
  if (/^[A-Z0-9_]*TIMEOUT[A-Z0-9_]*$/i.test(trimmed)) return true;
  return (
    /^\d[\d_]*$/.test(trimmed) && Number(trimmed.replaceAll('_', '')) >= minMs
  );
}

function findMaxInnerTimeoutMs(codeText: string): number {
  let maxMs = 0;
  for (const match of codeText.matchAll(INNER_TIMEOUT_OPT_RE)) {
    const ms = Number(match[1]!.replaceAll('_', ''));
    if (Number.isFinite(ms) && ms > maxMs) maxMs = ms;
  }
  return maxMs;
}

function scanHeavyTestTimeouts(
  input: HookTimeoutScanInput,
  maskedLines: readonly string[],
  findings: HookTimeoutFinding[],
): void {
  const {
    relFile,
    content,
    lines,
    stripLineComment,
    iterateCodeLines,
    hasRuleIgnore,
  } = input;

  const hasE2eRunCli = E2E_RUNCLI_IMPORT_RE.test(content);
  const hasChildSpawn = CHILD_PROCESS_SPAWN_IMPORT_RE.test(content);
  if (
    !GIT_FIXTURE_RE.test(content) &&
    !REAL_SUBPROCESS_TEST_RE.test(content) &&
    !hasE2eRunCli &&
    !hasChildSpawn &&
    !WIN_TRASH_CALL_RE.test(content)
  ) {
    return;
  }

  const directNameList = [
    'spawnSync',
    'execFileSync',
    'runAsync',
    'runPty\\w*',
  ];
  const directNameSet = new Set(['spawnSync', 'execFileSync', 'runAsync']);
  if (hasE2eRunCli) {
    directNameList.push('runCli');
    directNameSet.add('runCli');
  }
  if (hasChildSpawn) {
    directNameList.push('spawn');
    directNameSet.add('spawn');
  }
  const directRe = new RegExp(
    `(?:\\b(?:${directNameList.join('|')})|\\bBun\\.spawn)\\s*\\(`,
    'g',
  );
  const { helpers, weights } = collectLocalSubprocessHelpers(
    lines,
    maskedLines,
    iterateCodeLines,
    directRe,
    directNameSet,
  );
  const weightedHelpers = [...weights.entries()].filter(([, w]) => w > 0);
  const weightedHelperRes = weightedHelpers.map(([name, weight]) => ({
    weight,
    re: new RegExp(`\\b${name}\\s*\\(`, 'g'),
  }));
  const anySubprocParts = [
    ...directNameList,
    ...weightedHelpers.map(([name]) => name),
  ];
  const anySubprocRe = new RegExp(
    `(?:\\b(?:${anySubprocParts.join('|')})|\\bBun\\.spawn)\\s*\\(`,
  );

  iterateCodeLines(lines, (i, raw) => {
    const lineNoComment = stripLineComment(raw);
    const clean = maskedLines[i]!;
    const match = clean.match(TEST_CALL_RE);
    if (match === null || hasRuleIgnore(lines, i, 'test-subprocess-timeout')) {
      return;
    }
    const openCol = match.index! + match[0].length - 1;
    const call = scanCall(lines, maskedLines, i, openCol, stripLineComment);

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

    // 剥除在 test() 内部声明的局部 helper 定义体, 防止定义处与调用处重复计数
    const innerHelperLines = new Set<number>();
    for (const h of helpers) {
      if (h.startLine > call.startLine && h.endLine <= call.endLine) {
        for (let l = h.startLine; l <= h.endLine; l += 1) {
          innerHelperLines.add(l);
        }
      }
    }
    const execLines: string[] = [];
    for (let l = call.startLine; l <= call.endLine; l += 1) {
      if (innerHelperLines.has(l)) continue;
      const lineText = maskedLines[l]!;
      const start = l === call.startLine ? call.openCol : 0;
      const end = l === call.endLine ? call.endCol + 1 : lineText.length;
      execLines.push(lineText.slice(start, end));
    }
    const execText = execLines.join('\n');

    let subprocCount = (execText.match(directRe) ?? []).length;
    for (const { re, weight } of weightedHelperRes) {
      subprocCount += (execText.match(re) ?? []).length * weight;
    }

    // 3. 单条测试内多次 (>= 3, 含同文件辅助函数传递调用) 拉起真实外部子进程易超 Bun 5s 默认超时
    if (subprocCount >= 3 && !meetsTimeoutFloor(call.lastArgText, 15_000)) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message: `单条测试调用了 ${String(subprocCount)} 次外部子进程 (含本地辅助函数封装) 且未设 >= 15_000ms 扩展超时, 在 ARM / 并发 CI VM 下易超 Bun 5s 默认超时`,
      });
      return;
    }

    // 4. 在 for/while 循环内执行外部子进程易累积超出 Bun 5s 默认超时
    if (
      subprocCount >= 1 &&
      hasSubprocessInsideLoop(
        maskedLines,
        call,
        innerHelperLines,
        anySubprocRe,
      ) &&
      !meetsTimeoutFloor(call.lastArgText, 15_000)
    ) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message:
          '测试在循环内拉起外部子进程且未设 >= 15_000ms 扩展超时, 在并发 CI VM 下易超 Bun 5s 默认超时',
      });
      return;
    }

    // 5. 测试内子进程已显式设 >= 10_000ms 超时, 但外层 test() 仍留默认 5s 超时会被 Bun 提前强杀
    const maxInnerMs = findMaxInnerTimeoutMs(call.codeBodyText);
    if (
      subprocCount >= 1 &&
      maxInnerMs >= 10_000 &&
      !meetsTimeoutFloor(call.lastArgText, 10_000)
    ) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message: `测试内子进程已设 ${String(maxInnerMs)}ms 超时但外层 test() 未设 >= 10_000ms 扩展超时, 到达 Bun 5s 默认超时前即会被强杀`,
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
    iterateCodeLines,
    hasRuleIgnore,
  } = input;
  const findings: HookTimeoutFinding[] = [];
  const maskedLines = lines.map((line) =>
    maskLiteralsKeepCols(stripLineComment(line)),
  );

  scanHeavyTestTimeouts(input, maskedLines, findings);

  if (
    !EXTENDED_TEST_TIMEOUT_RE.test(content) &&
    !HEAVY_FIXTURE_RE.test(content)
  ) {
    return findings;
  }

  iterateCodeLines(lines, (i) => {
    const clean = maskedLines[i]!;
    const match = clean.match(HOOK_CALL_RE);
    if (match === null || hasRuleIgnore(lines, i, 'test-hook-timeout')) return;
    const openCol = match.index! + match[1]!.length;
    const { codeBodyText, lastArgText } = scanCall(
      lines,
      maskedLines,
      i,
      openCol,
      stripLineComment,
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
