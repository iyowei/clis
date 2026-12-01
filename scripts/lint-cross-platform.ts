/**
 * 跨平台 CI 稳定性静态闸门 (将 GitHub Actions 真实踩坑固化为本地 pre-push 物理拦截):
 * 触发方: `scripts/ci.ts` (`lint:platform` 并行只读闸门) 或手动执行。
 *
 * 规则清单 (对应 AGENTS.md「GitHub Actions 跨平台稳定性防线」):
 * - win32-cmd-verbatim:      禁止向 cmd.exe / ComSpec 传裸 ['/c', ...] 或漏传 windowsVerbatimArguments: true;
 * - env-empty-fallback:      禁止 HOME ?? USERPROFILE 或 ComSpec ?? 未用 .trim() 处理空串与大小写回退;
 * - posix-on-runtime-home:   禁止对 os.homedir() / USERPROFILE / APPDATA / LOCALAPPDATA 派生路径调 posix.basename/dirname;
 * - isolated-home-win32:     派生子进程的测试覆写 HOME 隔离环境时须同步覆盖 USERPROFILE;
 * - win32-bare-cmd-shim:     禁止直接 spawn("npm"|"npx"|"pnpm"|"yarn") 而不经 .cmd/shell 处理 (Windows ENOENT);
 * - darwin-usr-bin-make:     禁止测试直接调用 make 或 /usr/bin/make (macOS CI 空 HOME 下 xcrun 扫描超时);
 * - python-inline-arg:       禁止测试向 python -c 传入变量、模板或大段脚本 (Windows CreateProcessW 32KB 上限);
 * - win32-fileurltopath-host: 含 platform / win32 语境调用 fileURLToPath(url) 须显式传 { windows };
 * - pty-wizard-unisolated-probe: 经 PTY 驱动交互式 init 向导的测试须通过 PATH 桩目录隔离宿主外部探测命令 (如 macOS VM live ARP 网关);
 * - test-hook-timeout:       含扩展超时/重夹具文件的 I/O 或子进程测试钩子 (beforeEach/afterEach/beforeAll/afterAll) 须显式设 >=10_000ms 超时 (防 Bun 默认 5s 超时);
 * - test-subprocess-timeout: 测试与测试夹具中的 spawnSync/execFileSync 外部子进程超时须 >=10_000ms (防 3~4 核冷启动 CI VM / xcrun 代理 5s 抖动)。
 *
 * 用法: bun scripts/lint-cross-platform.ts
 * 退出码: 0 全绿; 1 检出违规 (逐条输出规则号、路径与行号)。
 */
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { REPO_ROOT, walkFiles } from './lint-doc-shared.ts';

export type CrossPlatformRuleId =
  | 'win32-cmd-verbatim'
  | 'env-empty-fallback'
  | 'posix-on-runtime-home'
  | 'isolated-home-win32'
  | 'win32-bare-cmd-shim'
  | 'darwin-usr-bin-make'
  | 'python-inline-arg'
  | 'win32-fileurltopath-host'
  | 'pty-wizard-unisolated-probe'
  | 'test-hook-timeout'
  | 'test-subprocess-timeout';

export interface CrossPlatformFinding {
  rule: CrossPlatformRuleId;
  file: string;
  line: number;
  message: string;
}

interface LineContext {
  relFile: string;
  lines: readonly string[];
  idx: number;
  lineNo: number;
  codeNoComment: string;
  codeNoStrings: string;
  isTest: boolean;
  isTestOrFixture: boolean;
  fileSpawnsSubprocess: boolean;
  fileHasCltMake: boolean;
  fileUsesPtyScript: boolean;
  fileIsolatesPath: boolean;
}

const CODE_EXTS = ['.ts', '.mts', '.mjs', '.js'] as const;
const TEST_FILE_RE = /\.(?:test|spec)\.(?:ts|mts|mjs|js)$/;
const TEST_OR_FIXTURE_RE =
  /(?:\.(?:test|spec|fixtures)|-fixtures)\.(?:ts|mts|mjs|js)$/;
const IGNORED_PATH_PARTS: ReadonlySet<string> = new Set([
  'scripts/lint-cross-platform.ts',
  'scripts/lint-cross-platform.test.ts',
  '.agents/skills/harden-loop/scripts/surface-scanner.ts',
  '.agents/skills/harden-loop/scripts/surface-scanner.test.ts',
]);

function stripLineComment(line: string): string {
  let quote: '"' | "'" | '`' | '' = '';
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i]!;
    if (quote !== '') {
      if (ch === '\\') {
        i += 1;
        continue;
      }
      if (ch === quote) quote = '';
      continue;
    }
    if (ch === '"' || ch === "'" || ch === '`') {
      quote = ch;
      continue;
    }
    if (ch === '/' && line[i + 1] === '/') return line.slice(0, i);
  }
  return line;
}

function stripQuotedStrings(code: string): string {
  return code
    .replace(/'(?:\\.|[^'\\])*'/g, "''")
    .replace(/"(?:\\.|[^"\\])*"/g, '""')
    .replace(/`(?:\\.|[^`\\])*`/g, '``');
}

function hasRuleIgnore(
  lines: readonly string[],
  idx: number,
  rule: CrossPlatformRuleId,
): boolean {
  const cur = lines[idx] ?? '';
  const prev = lines[idx - 1] ?? '';
  const marker = `xp-lint-ignore: ${rule}`;
  return cur.includes(marker) || prev.includes(marker);
}

function sliceWindow(
  lines: readonly string[],
  idx: number,
  before: number,
  after: number,
): string {
  return lines
    .slice(Math.max(0, idx - before), Math.min(lines.length, idx + after))
    .join('\n');
}

const RULE_MESSAGES: Record<CrossPlatformRuleId, string> = {
  'win32-cmd-verbatim':
    '向 Windows cmd.exe/ComSpec 传 ["/c", ...] 时必须改用 ["/d", "/s", "/c", `"${cmd}"`] 并设 windowsVerbatimArguments: true, 否则含双引号命令会被转义为 \\" 导致静默失效',
  'env-empty-fallback':
    '读取 HOME / ComSpec 环境变量禁止直接用 ?? 回退 (空串 "" 会阻断回退且须兼容 COMSPEC 大小写), 请用 env.X?.trim() || fallback',
  'posix-on-runtime-home':
    '对运行期家目录或 APPDATA 派生路径禁止调用 path.posix.basename/dirname, 请按 [\\\\/]+ 切分或按平台风味处理',
  'isolated-home-win32':
    '派生子进程的测试覆写 HOME 隔离环境时必须同步设置 USERPROFILE (及 APPDATA/LOCALAPPDATA/XDG_CONFIG_HOME), 防 Windows 下穿透真实家目录',
  'win32-bare-cmd-shim':
    '直接 spawn("npm"|"npx"|"pnpm"|"yarn") 在 Windows 上因 .cmd 壳层会 ENOENT 失败, 请改用 resolveNpmCommand 或经 ComSpec 处理',
  'darwin-usr-bin-make':
    '测试禁止直接调用 make 或 /usr/bin/make (macOS CI 隔离 HOME 下 xcrun 代理冷启动可能超时), 请优先使用 /Library/Developer/CommandLineTools/usr/bin/make 或注入桩',
  'python-inline-arg':
    '测试禁止向 python -c 传入变量、模板或大段脚本 (Windows CreateProcessW 命令行上限 32,767 字符会静默返回 status: null), 请写入临时脚本文件或经 stdin 传递',
  'win32-fileurltopath-host':
    '在含平台注入/Windows 分支的逻辑中调用 fileURLToPath(url) 必须显式传 { windows: ... }, 严禁隐式绑定宿主机 process.platform',
  'pty-wizard-unisolated-probe':
    'PTY 端到端测试驱动 init 交互向导时必须通过 PATH 前置沙箱桩目录隔离外部探测命令 (如 arp/ip), 严禁依赖 CI runner 实时内核网络状态',
  'test-hook-timeout':
    '生命周期钩子执行文件系统清理/子进程操作且所在测试含扩展超时或重夹具, 须显式传入 >= 10_000ms 超时参数 (防 CI 并发下命中 Bun 5s 默认钩子超时)',
  'test-subprocess-timeout':
    '测试/夹具中的 spawnSync/execFileSync 超时低于 10_000ms, 冷启动 3~4 核 CI VM 或 macOS xcrun 代理易触发偶发超时, 请设 >= 20_000ms',
};

function pushRule(
  findings: CrossPlatformFinding[],
  ctx: Pick<LineContext, 'relFile' | 'lineNo'>,
  rule: CrossPlatformRuleId,
  message: string = RULE_MESSAGES[rule],
): void {
  findings.push({ rule, file: ctx.relFile, line: ctx.lineNo, message });
}

function iterateCodeLines(
  lines: readonly string[],
  visit: (idx: number, raw: string) => void,
): void {
  let inBlockComment = false;
  for (let i = 0; i < lines.length; i += 1) {
    const raw = lines[i]!;
    const trimmed = raw.trim();
    if (inBlockComment) {
      if (trimmed.includes('*/')) inBlockComment = false;
      continue;
    }
    if (trimmed.startsWith('/*')) {
      if (!trimmed.includes('*/')) inBlockComment = true;
      continue;
    }
    if (trimmed.startsWith('//') || trimmed.startsWith('*')) continue;
    visit(i, raw);
  }
}

/** 规则组 1: cmd.exe 转义、环境变量回退、运行期家目录路径风味与子进程 HOME 隔离 */
function checkCoreRules(
  ctx: LineContext,
  findings: CrossPlatformFinding[],
): void {
  const { lines, idx, codeNoComment, codeNoStrings } = ctx;

  // 1. win32-cmd-verbatim
  if (
    !hasRuleIgnore(lines, idx, 'win32-cmd-verbatim') &&
    /\[\s*['"]\/c['"]\s*,/.test(codeNoComment)
  ) {
    const winText = sliceWindow(lines, idx, 8, 18);
    if (
      /\b(?:cmd\.exe|ComSpec|COMSPEC|shellBin|shellArgs|win32)\b/i.test(
        winText,
      ) &&
      !/\bwindowsVerbatimArguments\s*:\s*true\b/.test(winText)
    ) {
      pushRule(findings, ctx, 'win32-cmd-verbatim');
    }
  }

  // 2. env-empty-fallback
  if (!hasRuleIgnore(lines, idx, 'env-empty-fallback')) {
    const homeFallback =
      /(?:process\.)?env\.HOME\s*\?\?\s*(?:process\.)?env\.USERPROFILE/.test(
        codeNoStrings,
      ) && !codeNoStrings.includes('.trim()');
    const comspecFallback =
      /(?:process\.)?env\.ComSpec\s*\?\?/.test(codeNoStrings) &&
      (!codeNoStrings.includes('COMSPEC') ||
        !codeNoStrings.includes('.trim()'));
    if (homeFallback || comspecFallback) {
      pushRule(findings, ctx, 'env-empty-fallback');
    }
  }

  // 3. posix-on-runtime-home
  if (
    !hasRuleIgnore(lines, idx, 'posix-on-runtime-home') &&
    /\bposix\.(?:basename|dirname)\s*\([^)]*(?:homedir\s*\(|USERPROFILE|APPDATA|LOCALAPPDATA)/.test(
      codeNoStrings,
    )
  ) {
    pushRule(findings, ctx, 'posix-on-runtime-home');
  }

  // 4. isolated-home-win32
  if (
    ctx.isTest &&
    ctx.fileSpawnsSubprocess &&
    !hasRuleIgnore(lines, idx, 'isolated-home-win32') &&
    /^\s*HOME\s*:\s*(?!string\b|undefined\b)/.test(codeNoComment)
  ) {
    const envWin = sliceWindow(lines, idx, 10, 12);
    if (
      !/['"](?:sh|bash)['"]|install\.sh/.test(envWin) &&
      !/\bUSERPROFILE\b/.test(envWin)
    ) {
      pushRule(findings, ctx, 'isolated-home-win32');
    }
  }
}

/** 规则组 2: Windows .cmd 裸调用、macOS xcrun make、python -c 大脚本、fileURLToPath、PTY 与子进程超时 */
function checkExtendedRules(
  ctx: LineContext,
  findings: CrossPlatformFinding[],
): void {
  const { lines, idx, codeNoComment, codeNoStrings } = ctx;

  // 5. win32-bare-cmd-shim
  if (
    !hasRuleIgnore(lines, idx, 'win32-bare-cmd-shim') &&
    /\b(?:spawnSync|execFileSync|spawn)\s*\(\s*['"](?:npm|npx|pnpm|yarn)['"]/.test(
      codeNoComment,
    ) &&
    !/\bshell\s*:\s*true\b/.test(sliceWindow(lines, idx, 0, 10))
  ) {
    pushRule(findings, ctx, 'win32-bare-cmd-shim');
  }

  // 6. darwin-usr-bin-make
  if (
    ctx.isTest &&
    !hasRuleIgnore(lines, idx, 'darwin-usr-bin-make') &&
    (/\b(?:spawnSync|execFileSync|spawn)\s*\(\s*['"](?:\/usr\/bin\/)?make['"]/.test(
      codeNoComment,
    ) ||
      (!ctx.fileHasCltMake && /['"]\/usr\/bin\/make['"]/.test(codeNoComment)))
  ) {
    pushRule(findings, ctx, 'darwin-usr-bin-make');
  }

  // 7. python-inline-arg
  if (ctx.isTest && !hasRuleIgnore(lines, idx, 'python-inline-arg')) {
    const pyArgMatch = codeNoComment.match(/['"]-c['"]\s*,\s*([^,\]]+)/);
    if (
      pyArgMatch !== null &&
      /\b(?:python3?|TEST_PYTHON3?|python3Bin)\b/i.test(
        sliceWindow(lines, idx, 2, 3),
      )
    ) {
      const argExpr = pyArgMatch[1]!.trim();
      if (
        !/^'[^']{0,120}'$/.test(argExpr) &&
        !/^"[^"]{0,120}"$/.test(argExpr)
      ) {
        pushRule(findings, ctx, 'python-inline-arg');
      }
    }
  }

  // 8. win32-fileurltopath-host
  if (!hasRuleIgnore(lines, idx, 'win32-fileurltopath-host')) {
    const fupMatch = codeNoStrings.match(/\bfileURLToPath\s*\(([^)]+)\)/);
    if (
      fupMatch !== null &&
      !/\bimport\.meta\.url\b/.test(fupMatch[1]!) &&
      !fupMatch[1]!.includes(',') &&
      /\b(?:platform|win32|isWin|isWinUrl)\b/.test(
        sliceWindow(lines, idx, 15, 10),
      )
    ) {
      pushRule(findings, ctx, 'win32-fileurltopath-host');
    }
  }

  // 9. pty-wizard-unisolated-probe
  if (
    ctx.isTest &&
    ctx.fileUsesPtyScript &&
    !ctx.fileIsolatesPath &&
    !hasRuleIgnore(lines, idx, 'pty-wizard-unisolated-probe') &&
    /\b(?:runPty\w*|spawnSync|spawn)\s*\(/.test(codeNoComment)
  ) {
    const ptyCallWin = sliceWindow(lines, idx, 0, 6);
    const stmtEnd = ptyCallWin.indexOf(';');
    const callStmt = stmtEnd === -1 ? ptyCallWin : ptyCallWin.slice(0, stmtEnd);
    if (/\[\s*['"]init['"]/.test(callStmt)) {
      pushRule(findings, ctx, 'pty-wizard-unisolated-probe');
    }
  }

  // 11. test-subprocess-timeout
  if (
    ctx.isTestOrFixture &&
    !hasRuleIgnore(lines, idx, 'test-subprocess-timeout') &&
    /\b(?:spawnSync|execFileSync)\s*\(/.test(codeNoComment)
  ) {
    const cleanWin = lines
      .slice(idx, Math.min(lines.length, idx + 14))
      .map((line) => stripQuotedStrings(stripLineComment(line)))
      .join('\n');
    const stmtEnd = cleanWin.indexOf(';');
    const stmt = stmtEnd === -1 ? cleanWin : cleanWin.slice(0, stmtEnd);
    const timeoutMatch = stmt.match(/\btimeout\s*:\s*(\d[\d_]*)\b/);
    if (timeoutMatch !== null) {
      const ms = Number(timeoutMatch[1]!.replaceAll('_', ''));
      if (Number.isFinite(ms) && ms < 10_000) {
        pushRule(
          findings,
          ctx,
          'test-subprocess-timeout',
          `测试/夹具中的 spawnSync/execFileSync 超时 (${timeoutMatch[1]}ms) 低于 10_000ms, 冷启动 3~4 核 CI VM 或 macOS xcrun 代理易触发偶发超时, 请设 >= 20_000ms`,
        );
      }
    }
  }
}

const HOOK_CALL_RE = /\b(beforeEach|afterEach|beforeAll|afterAll)\s*\(/;
const HOOK_IO_RE =
  /\b(?:rmSync|rm|rmdirSync|rmdir|mkdirSync|mkdir|writeFileSync|writeFile|cleanup|detachWithRetry|makeWorkspace|spawnSync|execFileSync|spawn|hdiutil)\b/;
const EXTENDED_TEST_TIMEOUT_RE =
  /,\s*(?:1\d_?000|[2-9]\d_?000|[1-6]\d\d_?000|[A-Z0-9_]*TIMEOUT[A-Z0-9_]*)\s*,?\s*\)/;
const HEAVY_FIXTURE_RE = /\b(?:makeWideTree|hdiutil)\b/;

function sliceHookArg2(
  lines: readonly string[],
  comma: { line: number; col: number },
  endLine: number,
  closeCol: number,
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

function scanHookCall(
  lines: readonly string[],
  startIdx: number,
  openCol: number,
): { bodyText: string; arg2Text: string } {
  let depth = 0;
  let commaAt: { line: number; col: number } | null = null;
  const parts: string[] = [];

  for (let j = startIdx; j < lines.length; j += 1) {
    const clean = stripQuotedStrings(stripLineComment(lines[j]!));
    const colStart = j === startIdx ? openCol : 0;
    parts.push(clean.slice(colStart));
    for (let k = colStart; k < clean.length; k += 1) {
      const ch = clean[k]!;
      if (ch === '(') depth += 1;
      else if (ch === ',' && depth === 1 && commaAt === null)
        commaAt = { line: j, col: k };
      else if (ch === ')') {
        depth -= 1;
        if (depth === 0) {
          return {
            bodyText: parts.join('\n'),
            arg2Text:
              commaAt === null ? '' : sliceHookArg2(lines, commaAt, j, k),
          };
        }
      }
    }
  }
  return { bodyText: parts.join('\n'), arg2Text: '' };
}

function checkTestHookTimeouts(
  relFile: string,
  content: string,
  lines: readonly string[],
  findings: CrossPlatformFinding[],
): void {
  if (
    !EXTENDED_TEST_TIMEOUT_RE.test(content) &&
    !HEAVY_FIXTURE_RE.test(content)
  )
    return;

  iterateCodeLines(lines, (i, raw) => {
    const clean = stripQuotedStrings(stripLineComment(raw));
    const match = clean.match(HOOK_CALL_RE);
    if (match === null || hasRuleIgnore(lines, i, 'test-hook-timeout')) return;

    const openCol = match.index! + match[1]!.length;
    const { bodyText, arg2Text } = scanHookCall(lines, i, openCol);
    if (!HOOK_IO_RE.test(bodyText)) return;

    const validTimeout =
      /TIMEOUT/i.test(arg2Text) ||
      (/^\d[\d_]*$/.test(arg2Text) &&
        Number(arg2Text.replaceAll('_', '')) >= 10_000);
    if (!validTimeout) {
      pushRule(
        findings,
        { relFile, lineNo: i + 1 },
        'test-hook-timeout',
        `${match[1]} 执行文件系统清理/子进程操作且所在测试含扩展超时或重夹具, 须显式传入 >= 10_000ms 超时参数 (防 CI 并发下命中 Bun 5s 默认钩子超时)`,
      );
    }
  });
}

/** 扫描单份源码文本并返回跨平台红线违规项 (纯函数, 便于单测直接覆盖) */
export function scanSourceForCrossPlatformIssues(
  relFile: string,
  content: string,
): CrossPlatformFinding[] {
  const findings: CrossPlatformFinding[] = [];
  const lines = content.split('\n');
  const isTest = TEST_FILE_RE.test(relFile);
  const isTestOrFixture = TEST_OR_FIXTURE_RE.test(relFile);
  const fileSpawnsSubprocess = /\b(?:spawnSync|execFileSync|spawn)\s*\(/.test(
    content,
  );
  const fileHasCltMake = content.includes('CommandLineTools/usr/bin/make');
  const fileUsesPtyScript =
    /['"]script['"]/.test(content) && content.includes('/dev/null');
  const fileIsolatesPath = /\benv\.PATH\b|^\s*PATH\s*:/m.test(content);

  iterateCodeLines(lines, (i, raw) => {
    const codeNoComment = stripLineComment(raw);
    const ctx: LineContext = {
      relFile,
      lines,
      idx: i,
      lineNo: i + 1,
      codeNoComment,
      codeNoStrings: stripQuotedStrings(codeNoComment),
      isTest,
      isTestOrFixture,
      fileSpawnsSubprocess,
      fileHasCltMake,
      fileUsesPtyScript,
      fileIsolatesPath,
    };
    checkCoreRules(ctx, findings);
    checkExtendedRules(ctx, findings);
  });
  if (isTest) checkTestHookTimeouts(relFile, content, lines, findings);

  return findings;
}

/** 扫描仓库全部脚本与源码 (跳过 dist / assets / template-skeletons / 类型声明) */
export function scanRepoCrossPlatformIssues(
  root: string = REPO_ROOT,
): CrossPlatformFinding[] {
  const files = walkFiles(root, CODE_EXTS).filter(
    (rel) =>
      !rel.endsWith('.d.ts') &&
      !rel.endsWith('.d.mts') &&
      !IGNORED_PATH_PARTS.has(rel),
  );
  const findings: CrossPlatformFinding[] = [];
  for (const rel of files) {
    const content = readFileSync(join(root, rel), 'utf8');
    findings.push(...scanSourceForCrossPlatformIssues(rel, content));
  }
  return findings;
}

function main(): void {
  const findings = scanRepoCrossPlatformIssues();
  if (findings.length === 0) {
    process.stdout.write('跨平台 CI 稳定性闸门全绿 ✓ (11 项红线规则零违规)\n');
    return;
  }
  process.stderr.write(`检出 ${findings.length} 项跨平台 CI 红线违规:\n`);
  for (const f of findings) {
    process.stderr.write(`  [${f.rule}] ${f.file}:${f.line} — ${f.message}\n`);
  }
  process.exitCode = 1;
}

if (import.meta.main) main();
