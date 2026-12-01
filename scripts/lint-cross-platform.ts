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
 * - test-hook-timeout:       含扩展超时/重夹具文件的 I/O 或子进程测试钩子 (beforeEach/afterEach/beforeAll/afterAll) 须显式设 >=10_000ms 超时 (防 Bun 默认 5s 超时)。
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
  | 'test-hook-timeout';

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
  fileSpawnsSubprocess: boolean;
  fileHasCltMake: boolean;
  fileUsesPtyScript: boolean;
  fileIsolatesPath: boolean;
}

const CODE_EXTS = ['.ts', '.mts', '.mjs', '.js'] as const;
const TEST_FILE_RE = /\.(?:test|spec)\.(?:ts|mts|mjs|js)$/;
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

/** 规则组 1: cmd.exe 转义、环境变量回退、运行期家目录路径风味与子进程 HOME 隔离 */
function checkCoreRules(
  ctx: LineContext,
  findings: CrossPlatformFinding[],
): void {
  const { relFile, lines, idx, lineNo, codeNoComment, codeNoStrings } = ctx;

  // 1. win32-cmd-verbatim
  if (
    !hasRuleIgnore(lines, idx, 'win32-cmd-verbatim') &&
    /\[\s*['"]\/c['"]\s*,/.test(codeNoComment)
  ) {
    const winText = sliceWindow(lines, idx, 8, 18);
    const isCmdCtx =
      /\b(?:cmd\.exe|ComSpec|COMSPEC|shellBin|shellArgs|win32)\b/i.test(
        winText,
      );
    if (isCmdCtx && !/\bwindowsVerbatimArguments\s*:\s*true\b/.test(winText)) {
      findings.push({
        rule: 'win32-cmd-verbatim',
        file: relFile,
        line: lineNo,
        message:
          '向 Windows cmd.exe/ComSpec 传 ["/c", ...] 时必须改用 ["/d", "/s", "/c", `"${cmd}"`] 并设 windowsVerbatimArguments: true, 否则含双引号命令会被转义为 \\" 导致静默失效',
      });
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
      findings.push({
        rule: 'env-empty-fallback',
        file: relFile,
        line: lineNo,
        message:
          '读取 HOME / ComSpec 环境变量禁止直接用 ?? 回退 (空串 "" 会阻断回退且须兼容 COMSPEC 大小写), 请用 env.X?.trim() || fallback',
      });
    }
  }

  // 3. posix-on-runtime-home
  if (
    !hasRuleIgnore(lines, idx, 'posix-on-runtime-home') &&
    /\bposix\.(?:basename|dirname)\s*\([^)]*(?:homedir\s*\(|USERPROFILE|APPDATA|LOCALAPPDATA)/.test(
      codeNoStrings,
    )
  ) {
    findings.push({
      rule: 'posix-on-runtime-home',
      file: relFile,
      line: lineNo,
      message:
        '对运行期家目录或 APPDATA 派生路径禁止调用 path.posix.basename/dirname, 请按 [\\\\/]+ 切分或按平台风味处理',
    });
  }

  // 4. isolated-home-win32
  if (
    ctx.isTest &&
    ctx.fileSpawnsSubprocess &&
    !hasRuleIgnore(lines, idx, 'isolated-home-win32') &&
    /^\s*HOME\s*:\s*(?!string\b|undefined\b)/.test(codeNoComment)
  ) {
    const envWin = sliceWindow(lines, idx, 10, 12);
    const isPosixShellOnly = /['"](?:sh|bash)['"]|install\.sh/.test(envWin);
    if (!isPosixShellOnly && !/\bUSERPROFILE\b/.test(envWin)) {
      findings.push({
        rule: 'isolated-home-win32',
        file: relFile,
        line: lineNo,
        message:
          '派生子进程的测试覆写 HOME 隔离环境时必须同步设置 USERPROFILE (及 APPDATA/LOCALAPPDATA/XDG_CONFIG_HOME), 防 Windows 下穿透真实家目录',
      });
    }
  }
}

/** 规则组 2: Windows .cmd 裸调用、macOS xcrun make、python -c 大脚本与 fileURLToPath 平台耦合 */
function checkExtendedRules(
  ctx: LineContext,
  findings: CrossPlatformFinding[],
): void {
  const { relFile, lines, idx, lineNo, codeNoComment, codeNoStrings } = ctx;

  // 5. win32-bare-cmd-shim: 直接 spawn npm/npx/pnpm/yarn 缺 shell 处理
  if (
    !hasRuleIgnore(lines, idx, 'win32-bare-cmd-shim') &&
    /\b(?:spawnSync|execFileSync|spawn)\s*\(\s*['"](?:npm|npx|pnpm|yarn)['"]/.test(
      codeNoComment,
    )
  ) {
    const callWin = sliceWindow(lines, idx, 0, 10);
    if (!/\bshell\s*:\s*true\b/.test(callWin)) {
      findings.push({
        rule: 'win32-bare-cmd-shim',
        file: relFile,
        line: lineNo,
        message:
          '直接 spawn("npm"|"npx"|"pnpm"|"yarn") 在 Windows 上因 .cmd 壳层会 ENOENT 失败, 请改用 resolveNpmCommand 或经 ComSpec 处理',
      });
    }
  }

  // 6. darwin-usr-bin-make: 测试直接调 make / /usr/bin/make
  if (
    ctx.isTest &&
    !hasRuleIgnore(lines, idx, 'darwin-usr-bin-make') &&
    (/\b(?:spawnSync|execFileSync|spawn)\s*\(\s*['"](?:\/usr\/bin\/)?make['"]/.test(
      codeNoComment,
    ) ||
      (!ctx.fileHasCltMake && /['"]\/usr\/bin\/make['"]/.test(codeNoComment)))
  ) {
    findings.push({
      rule: 'darwin-usr-bin-make',
      file: relFile,
      line: lineNo,
      message:
        '测试禁止直接调用 make 或 /usr/bin/make (macOS CI 隔离 HOME 下 xcrun 代理冷启动可能超时), 请优先使用 /Library/Developer/CommandLineTools/usr/bin/make 或注入桩',
    });
  }

  // 7. python-inline-arg: 测试向 python -c 传入变量、模板或超长脚本
  if (ctx.isTest && !hasRuleIgnore(lines, idx, 'python-inline-arg')) {
    const pyArgMatch = codeNoComment.match(/['"]-c['"]\s*,\s*([^,\]]+)/);
    if (pyArgMatch !== null) {
      const pyWin = sliceWindow(lines, idx, 2, 3);
      if (/\b(?:python3?|TEST_PYTHON3?|python3Bin)\b/i.test(pyWin)) {
        const argExpr = pyArgMatch[1]!.trim();
        const isTinyLiteral =
          /^'[^']{0,120}'$/.test(argExpr) || /^"[^"]{0,120}"$/.test(argExpr);
        if (!isTinyLiteral) {
          findings.push({
            rule: 'python-inline-arg',
            file: relFile,
            line: lineNo,
            message:
              '测试禁止向 python -c 传入变量、模板或大段脚本 (Windows CreateProcessW 命令行上限 32,767 字符会静默返回 status: null), 请写入临时脚本文件或经 stdin 传递',
          });
        }
      }
    }
  }

  // 8. win32-fileurltopath-host: 平台解耦语境下调用 fileURLToPath 未显式传 { windows }
  if (!hasRuleIgnore(lines, idx, 'win32-fileurltopath-host')) {
    const fupMatch = codeNoStrings.match(/\bfileURLToPath\s*\(([^)]+)\)/);
    if (fupMatch !== null) {
      const argsText = fupMatch[1]!;
      const usesMetaUrl = /\bimport\.meta\.url\b/.test(argsText);
      const hasSecondArg = argsText.includes(',');
      if (!usesMetaUrl && !hasSecondArg) {
        const ctxWin = sliceWindow(lines, idx, 15, 10);
        if (/\b(?:platform|win32|isWin|isWinUrl)\b/.test(ctxWin)) {
          findings.push({
            rule: 'win32-fileurltopath-host',
            file: relFile,
            line: lineNo,
            message:
              '在含平台注入/Windows 分支的逻辑中调用 fileURLToPath(url) 必须显式传 { windows: ... }, 严禁隐式绑定宿主机 process.platform',
          });
        }
      }
    }
  }

  // 9. pty-wizard-unisolated-probe: PTY 测试驱动 ['init'] 向导未隔离 PATH (如 CI VM 实时 ARP 表注入额外交互步)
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
      findings.push({
        rule: 'pty-wizard-unisolated-probe',
        file: relFile,
        line: lineNo,
        message:
          'PTY 端到端测试驱动 init 交互向导时必须通过 PATH 前置沙箱桩目录隔离外部探测命令 (如 arp/ip), 严禁依赖 CI runner 实时内核网络状态',
      });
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

  let inBlockComment = false;
  for (let i = 0; i < lines.length; i += 1) {
    const trimmed = lines[i]!.trim();
    if (inBlockComment) {
      if (trimmed.includes('*/')) inBlockComment = false;
      continue;
    }
    if (trimmed.startsWith('/*')) {
      if (!trimmed.includes('*/')) inBlockComment = true;
      continue;
    }
    if (trimmed.startsWith('//') || trimmed.startsWith('*')) continue;

    const clean = stripQuotedStrings(stripLineComment(lines[i]!));
    const match = clean.match(HOOK_CALL_RE);
    if (match === null || hasRuleIgnore(lines, i, 'test-hook-timeout'))
      continue;

    const openCol = match.index! + match[1]!.length;
    const { bodyText, arg2Text } = scanHookCall(lines, i, openCol);
    if (!HOOK_IO_RE.test(bodyText)) continue;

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
  }
}

/** 扫描单份源码文本并返回跨平台红线违规项 (纯函数, 便于单测直接覆盖) */
export function scanSourceForCrossPlatformIssues(
  relFile: string,
  content: string,
): CrossPlatformFinding[] {
  const findings: CrossPlatformFinding[] = [];
  const lines = content.split('\n');
  const isTest = TEST_FILE_RE.test(relFile);
  const fileSpawnsSubprocess = /\b(?:spawnSync|execFileSync|spawn)\s*\(/.test(
    content,
  );
  const fileHasCltMake = content.includes('CommandLineTools/usr/bin/make');
  const fileUsesPtyScript =
    /['"]script['"]/.test(content) && content.includes('/dev/null');
  const fileIsolatesPath = /\benv\.PATH\b|^\s*PATH\s*:/m.test(content);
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

    const codeNoComment = stripLineComment(raw);
    const codeNoStrings = stripQuotedStrings(codeNoComment);
    const ctx: LineContext = {
      relFile,
      lines,
      idx: i,
      lineNo: i + 1,
      codeNoComment,
      codeNoStrings,
      isTest,
      fileSpawnsSubprocess,
      fileHasCltMake,
      fileUsesPtyScript,
      fileIsolatesPath,
    };
    checkCoreRules(ctx, findings);
    checkExtendedRules(ctx, findings);
  }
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
    process.stdout.write('跨平台 CI 稳定性闸门全绿 ✓ (10 项红线规则零违规)\n');
    return;
  }
  process.stderr.write(`检出 ${findings.length} 项跨平台 CI 红线违规:\n`);
  for (const f of findings) {
    process.stderr.write(`  [${f.rule}] ${f.file}:${f.line} — ${f.message}\n`);
  }
  process.exitCode = 1;
}

if (import.meta.main) main();
