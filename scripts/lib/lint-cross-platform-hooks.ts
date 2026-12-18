/**
 * 跨平台测试生命周期钩子、git 临时仓库、多子进程与真机 COM 测试超时扫描原语
 * (由 `lint-cross-platform.ts` 调用)。
 */
import {
  type Cursor,
  type ScannedCall,
  collectTopLevelNumericConsts,
  escapeRegExp,
  findMatchingClose,
  findMaxInnerTimeoutMs,
  hasSubprocessInsideLoop,
  makeHelperCallRe,
  maskSourceKeepCols,
  skipWs,
  sliceBounds,
} from './lint-cross-platform-mask.ts';
import { collectLocalSubprocessHelpers } from './lint-cross-platform-scan.ts';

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

const HOOK_CALL_RE =
  /(?<![.\w$])(beforeEach|afterEach|beforeAll|afterAll)\s*\(/;
const HOOK_IO_RE =
  /\b(?:rmSync|rm|rmdirSync|rmdir|mkdirSync|mkdir|writeFileSync|writeFile|cleanup|detachWithRetry|makeWorkspace|spawnSync|execFileSync|spawn|hdiutil)\b/;
const GIT_FIXTURE_RE = /\bmakeTempRepo\s*\(/;
const E2E_RUNCLI_IMPORT_RE =
  /import\s*\{[^}]*\brunCli\b[^}]*\}\s*from\s*['"][^'"]*e2e\.fixtures[^'"]*['"]/;
const CHILD_PROCESS_SPAWN_IMPORT_RE =
  /import\s*\{[^}]*\bspawn\b[^}]*\}\s*from\s*['"]node:child_process['"]/;
const REAL_SUBPROCESS_TEST_RE =
  /(?:(?<![.\w$])(?:spawnSync|execFileSync|runAsync|runPty\w*)|\bBun\.spawn(?:Sync)?)\s*\(/;
const WIN_TRASH_CALL_RE = /\bmoveToTrash\s*\(/;
const NATIVE_CODEC_CALL_RE =
  /(?:\.avif\s*\(|\boptimizeLossless(?:Png|Jpeg)\s*\()/;
const EXTENDED_TEST_TIMEOUT_RE =
  /(?:,\s*|\btimeout\s*:\s*)(?:1\d_?000|[2-9]\d_?000|[1-6]\d\d_?000|[A-Z0-9_]*TIMEOUT[A-Z0-9_]*)\s*,?\s*[})]/;
const HEAVY_FIXTURE_RE = /\b(?:makeWideTree|hdiutil)\b/;
const OPTIONS_TIMEOUT_RE = /\btimeout\s*:\s*(\d[\d_]*|[A-Za-z_$][\w$]*)\b/;
const TEST_MODIFIERS = new Set([
  'if',
  'skipIf',
  'only',
  'todo',
  'concurrent',
  'each',
  'serial',
]);

function walkTestModifiers(
  maskedLines: readonly string[],
  start: Cursor,
): Cursor | null {
  let cur: Cursor | null = start;
  while (cur !== null) {
    cur = skipWs(maskedLines, cur, cur.line + 25);
    if (cur === null) return null;
    const text = maskedLines[cur.line]!;
    if (text[cur.col] !== '.') return text[cur.col] === '(' ? cur : null;
    const mod = text.slice(cur.col + 1).match(/^([A-Za-z_$][\w$]*)/);
    if (mod === null || !TEST_MODIFIERS.has(mod[1]!)) return null;
    cur = skipWs(
      maskedLines,
      { line: cur.line, col: cur.col + 1 + mod[1]!.length },
      cur.line + 25,
    );
    if (cur !== null && maskedLines[cur.line]![cur.col] === '(') {
      cur = findMatchingClose(maskedLines, cur, '()', cur.line + 25);
    }
  }
  return null;
}

function findTestCallOpen(
  maskedLines: readonly string[],
  lineIdx: number,
): Cursor | null {
  const text = maskedLines[lineIdx]!;
  for (const m of text.matchAll(/(?<![.\w$])test\b/g)) {
    const idx = m.index!;
    if (/\bfunction\s+$/.test(text.slice(0, idx))) continue;
    const open = walkTestModifiers(maskedLines, {
      line: lineIdx,
      col: idx + 4,
    });
    if (open !== null) return open;
  }
  return null;
}

function collectCallArgHints(
  maskedLines: readonly string[],
  commas: ReadonlyArray<Cursor>,
  closeCur: Cursor,
): { secondArgText: string; lastArgText: string } {
  let lastArgText = '';
  for (let idx = commas.length - 1; idx >= 0; idx -= 1) {
    const s = commas[idx]!;
    const e = idx === commas.length - 1 ? closeCur : commas[idx + 1]!;
    const text = sliceBounds(maskedLines, {
      startLine: s.line,
      startCol: s.col + 1,
      endLine: e.line,
      endCol: e.col,
    });
    if (text !== '') {
      lastArgText = text;
      break;
    }
  }
  const secondArgText =
    commas.length >= 2
      ? sliceBounds(maskedLines, {
          startLine: commas[0]!.line,
          startCol: commas[0]!.col + 1,
          endLine: commas[1]!.line,
          endCol: commas[1]!.col,
        })
      : '';
  return { secondArgText, lastArgText };
}

function scanCall(
  maskedLines: readonly string[],
  startIdx: number,
  openCol: number,
): ScannedCall {
  let depth = 0;
  const commas: Cursor[] = [];
  const codeParts: string[] = [];

  for (let j = startIdx; j < maskedLines.length; j += 1) {
    const clean = maskedLines[j]!;
    const colStart = j === startIdx ? openCol : 0;
    codeParts.push(clean.slice(colStart));
    for (let k = colStart; k < clean.length; k += 1) {
      const ch = clean[k]!;
      if (ch === '(') depth += 1;
      else if (ch === ',' && depth === 1) commas.push({ line: j, col: k });
      else if (ch === ')') {
        depth -= 1;
        if (depth === 0) {
          codeParts[codeParts.length - 1] = clean.slice(colStart, k + 1);
          const hints = collectCallArgHints(maskedLines, commas, {
            line: j,
            col: k,
          });
          return {
            startLine: startIdx,
            endLine: j,
            openCol,
            endCol: k,
            codeBodyText: codeParts.join('\n'),
            ...hints,
          };
        }
      }
    }
  }
  const last = maskedLines.length - 1;
  return {
    startLine: startIdx,
    endLine: last,
    openCol,
    endCol: (maskedLines[last] ?? '').length,
    codeBodyText: codeParts.join('\n'),
    secondArgText: '',
    lastArgText: '',
  };
}

function valueMeetsFloor(
  raw: string,
  minMs: number,
  fileConsts: ReadonlyMap<string, number>,
): boolean {
  const trimmed = raw.trim();
  if (/^\d[\d_]*$/.test(trimmed)) {
    return Number(trimmed.replaceAll('_', '')) >= minMs;
  }
  if (/^[A-Za-z_$][\w$]*$/.test(trimmed)) {
    if (fileConsts.has(trimmed)) return fileConsts.get(trimmed)! >= minMs;
    return /^[A-Z0-9_]*TIMEOUT[A-Z0-9_]*$/i.test(trimmed);
  }
  return false;
}

function meetsTimeoutFloor(
  argText: string,
  minMs: number,
  fileConsts: ReadonlyMap<string, number>,
): boolean {
  const trimmed = argText.trim();
  if (valueMeetsFloor(trimmed, minMs, fileConsts)) return true;
  if (trimmed.startsWith('{') && trimmed.endsWith('}')) {
    const optMatch = trimmed.match(OPTIONS_TIMEOUT_RE);
    if (optMatch !== null) {
      return valueMeetsFloor(optMatch[1]!, minMs, fileConsts);
    }
  }
  return false;
}

function hasSufficientTimeout(
  call: ScannedCall,
  minMs: number,
  fileConsts: ReadonlyMap<string, number>,
): boolean {
  return (
    meetsTimeoutFloor(call.lastArgText, minMs, fileConsts) ||
    meetsTimeoutFloor(call.secondArgText, minMs, fileConsts)
  );
}

function scanHeavyTestTimeouts(
  input: HookTimeoutScanInput,
  maskedLines: readonly string[],
  fileConsts: ReadonlyMap<string, number>,
  findings: HookTimeoutFinding[],
): void {
  const { relFile, content, lines, hasRuleIgnore } = input;

  const hasE2eRunCli = E2E_RUNCLI_IMPORT_RE.test(content);
  const hasChildSpawn = CHILD_PROCESS_SPAWN_IMPORT_RE.test(content);
  if (
    !GIT_FIXTURE_RE.test(content) &&
    !REAL_SUBPROCESS_TEST_RE.test(content) &&
    !hasE2eRunCli &&
    !hasChildSpawn &&
    !WIN_TRASH_CALL_RE.test(content) &&
    !NATIVE_CODEC_CALL_RE.test(content)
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
    `(?:(?<![.\\w$])(?:${directNameList.join('|')})|\\bBun\\.spawn(?:Sync)?)\\s*\\(`,
    'g',
  );
  const { helpers, weights, loopHelpers, innerTimeouts } =
    collectLocalSubprocessHelpers(
      maskedLines,
      directRe,
      directNameSet,
      fileConsts,
    );
  const weightedHelpers = [...weights.entries()].filter(([, w]) => w > 0);
  const weightedHelperEntries = weightedHelpers.map(([name, weight]) => ({
    name,
    weight,
    re: makeHelperCallRe(name),
    isLoop: loopHelpers.has(name),
    innerTimeoutMs: innerTimeouts.get(name) ?? 0,
  }));
  const anySubprocParts = [
    ...directNameList,
    ...weightedHelpers.map(
      ([name]) => `${escapeRegExp(name)}(?:\\s*<[^<>\\n]*>)?`,
    ),
  ];
  const anySubprocRe = new RegExp(
    `(?:(?<![.\\w$])(?:${anySubprocParts.join('|')})|\\bBun\\.spawn(?:Sync)?)\\s*\\(`,
  );

  for (let i = 0; i < maskedLines.length; i += 1) {
    if (maskedLines[i]!.trim() === '') continue;
    const openCur = findTestCallOpen(maskedLines, i);
    if (
      openCur === null ||
      hasRuleIgnore(lines, i, 'test-subprocess-timeout')
    ) {
      continue;
    }
    const call = scanCall(maskedLines, openCur.line, openCur.col);

    // 1. Windows 真机 PowerShell + COM 回收站测试在冷 VM 下单次可达 15~25s, 须显式 >= 60_000ms
    const rawHeader = lines.slice(i, openCur.line + 1).join('\n');
    const isWin32Test =
      /\bwin32\b/.test(rawHeader) || /\bwin32\b/.test(call.codeBodyText);
    if (
      isWin32Test &&
      WIN_TRASH_CALL_RE.test(call.codeBodyText) &&
      !/\bexecFile\s*:/.test(call.codeBodyText) &&
      !hasSufficientTimeout(call, 60_000, fileConsts)
    ) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message:
          'Windows 真机 PowerShell 回收站测试在冷启动 CI 虚拟机易超 30s, 须显式传入 >= 60_000ms 超时参数',
      });
      continue;
    }

    // 2. git temp repo 测试在 Windows / ARM 并发下易超 Bun 5s 默认超时
    if (
      GIT_FIXTURE_RE.test(call.codeBodyText) &&
      !hasSufficientTimeout(call, 10_000, fileConsts)
    ) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message:
          '包含 makeTempRepo (git init/commit) 的测试须显式传入 >= 10_000ms 超时参数 (防 Windows/ARM 并发下命中 Bun 5s 默认超时)',
      });
      continue;
    }

    // 2b. 重型原生图像编码 (AVIF / 无损 PNG/JPEG 竞速) 在 4 核 ARM/CI VM 下易超 Bun 5s 默认超时
    if (
      NATIVE_CODEC_CALL_RE.test(call.codeBodyText) &&
      !hasSufficientTimeout(call, 15_000, fileConsts)
    ) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message:
          '包含重型原生图像编码 (.avif / optimizeLosslessPng / optimizeLosslessJpeg) 的测试须显式传入 >= 15_000ms 超时参数 (防 4 核 ARM/CI 并发下命中 Bun 5s 默认超时)',
      });
      continue;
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
    let callsLoopHelper = false;
    let maxInnerMs = findMaxInnerTimeoutMs(call.codeBodyText, fileConsts);
    for (const entry of weightedHelperEntries) {
      const cnt = (execText.match(entry.re) ?? []).length;
      if (cnt === 0) continue;
      subprocCount += cnt * entry.weight;
      if (entry.isLoop) callsLoopHelper = true;
      if (entry.innerTimeoutMs > maxInnerMs) maxInnerMs = entry.innerTimeoutMs;
    }

    // 3. 单条测试内多次 (>= 3, 含同文件辅助函数传递调用) 拉起真实外部子进程易超 Bun 5s 默认超时
    if (subprocCount >= 3 && !hasSufficientTimeout(call, 15_000, fileConsts)) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message: `单条测试调用了 ${String(subprocCount)} 次外部子进程 (含本地辅助函数封装) 且未设 >= 15_000ms 扩展超时, 在 ARM / 并发 CI VM 下易超 Bun 5s 默认超时`,
      });
      continue;
    }

    // 4. 在 for / for await / while / do-while 循环内执行外部子进程 (含封装在辅助函数内的循环)
    if (
      subprocCount >= 1 &&
      (callsLoopHelper ||
        hasSubprocessInsideLoop(
          maskedLines,
          call,
          innerHelperLines,
          anySubprocRe,
        )) &&
      !hasSufficientTimeout(call, 15_000, fileConsts)
    ) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message:
          '测试在循环内拉起外部子进程 (含本地辅助函数循环封装) 且未设 >= 15_000ms 扩展超时, 在并发 CI VM 下易超 Bun 5s 默认超时',
      });
      continue;
    }

    // 5. 测试内子进程 (含本地辅助函数内层超时) 已设 >= 10_000ms 超时, 但外层 test() 仍留默认 5s 超时
    if (
      subprocCount >= 1 &&
      maxInnerMs >= 10_000 &&
      !hasSufficientTimeout(call, 10_000, fileConsts)
    ) {
      findings.push({
        rule: 'test-subprocess-timeout',
        file: relFile,
        line: i + 1,
        message: `测试内子进程已设 ${String(maxInnerMs)}ms 超时但外层 test() 未设 >= 10_000ms 扩展超时, 到达 Bun 5s 默认超时前即会被强杀`,
      });
    }
  }
}

/** 扫描单测文件内的生命周期钩子、重夹具与多子进程测试超时 */
export function scanTestHookAndFixtureTimeouts(
  input: HookTimeoutScanInput,
): HookTimeoutFinding[] {
  const { relFile, content, lines, hasRuleIgnore } = input;
  const findings: HookTimeoutFinding[] = [];
  const maskedLines = maskSourceKeepCols(lines);
  const fileConsts = collectTopLevelNumericConsts(maskedLines);

  scanHeavyTestTimeouts(input, maskedLines, fileConsts, findings);

  if (
    !EXTENDED_TEST_TIMEOUT_RE.test(content) &&
    !HEAVY_FIXTURE_RE.test(content)
  ) {
    return findings;
  }

  for (let i = 0; i < maskedLines.length; i += 1) {
    const clean = maskedLines[i]!;
    if (clean.trim() === '') continue;
    const match = clean.match(HOOK_CALL_RE);
    if (match === null || hasRuleIgnore(lines, i, 'test-hook-timeout'))
      continue;
    const openCol = match.index! + match[0].length - 1;
    const call = scanCall(maskedLines, i, openCol);
    if (!HOOK_IO_RE.test(call.codeBodyText)) continue;
    if (!hasSufficientTimeout(call, 10_000, fileConsts)) {
      findings.push({
        rule: 'test-hook-timeout',
        file: relFile,
        line: i + 1,
        message: `${match[1]} 执行文件系统清理/子进程操作且所在测试含扩展超时或重夹具, 须显式传入 >= 10_000ms 超时参数 (防 CI 并发下命中 Bun 5s 默认钩子超时)`,
      });
    }
  }

  return findings;
}
