/**
 * 确定性攻击面提取器:
 * 1. LCOV 真实测试覆盖率零命中连续区间提取 (UNCOVERED_RANGE);
 * 2. 静态容错、路径软链安全、跨平台红线 (AGENTS.md) 扫描;
 * 3. Skill 文档 ↔ CLI 注册表双向漂移扫描 (DOC_CONTRACT_DRIFT);
 * 4. 联动内置黑盒 CLI 模糊探针器 (CLI_FUZZ_ANOMALY)。
 */
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { runCliFuzzProbes } from './cli-fuzz-probe.ts';
import { sha256File, sha256Hex } from './fs-guard.ts';
import {
  type UncoveredBlock,
  collectLcovCoverage,
  parseLcovUncoveredBlocks,
} from './lcov-parser.ts';
import { isTestFile } from './target-discovery.ts';
import type {
  AttackSurface,
  SlicePlan,
  SurfaceCategory,
  SurfaceSeverity,
  TargetMetadata,
} from './types.ts';

export { parseLcovUncoveredBlocks };

export interface ScanSurfaceOptions {
  includeCoverage?: boolean;
  includeCliFuzz?: boolean;
  onlySlice?: number;
}

function makeSurface(params: {
  sliceIndex: number;
  category: SurfaceCategory;
  severity: SurfaceSeverity;
  file: string;
  line: number;
  endLine: number;
  anchorKey: string;
  summary: string;
  suggestedProbe: string;
  fileSha256: string;
}): AttackSurface {
  return {
    id: `surf-${sha256Hex(`${params.category}::${params.file}::${params.anchorKey}`, 10)}`,
    sliceIndex: params.sliceIndex,
    category: params.category,
    severity: params.severity,
    file: params.file,
    line: params.line,
    endLine: params.endLine,
    summary: params.summary,
    suggestedProbe: params.suggestedProbe,
    fileSha256: params.fileSha256,
  };
}

function stripCommentsAndLiterals(line: string): string {
  const withoutStrings = line
    .replace(/'(?:\\.|[^'\\])*'/g, "''")
    .replace(/"(?:\\.|[^"\\])*"/g, '""')
    .replace(/`(?:\\.|[^`\\])*`/g, '``')
    .replace(/\/(?:\\.|\[[^\]]*\]|[^/\\\n])+\/[a-z]*/g, '/r/');
  const idx = withoutStrings.indexOf('//');
  return idx >= 0 ? withoutStrings.slice(0, idx) : withoutStrings;
}

function collectCallWindow(
  lines: readonly string[],
  startLineIdx: number,
  maxLines = 28,
): string {
  const limit = Math.min(lines.length, startLineIdx + maxLines);
  const buf: string[] = [];
  let depth = 0;
  let started = false;
  for (let k = startLineIdx; k < limit; k += 1) {
    const raw = lines[k]!;
    buf.push(raw);
    const cleaned = stripCommentsAndLiterals(raw);
    for (const ch of cleaned) {
      if (ch === '(') {
        depth += 1;
        started = true;
      } else if (ch === ')') {
        depth -= 1;
        if (started && depth <= 0) return buf.join('\n');
      }
    }
  }
  return buf.join('\n');
}

function scanProdFileSurfaces(
  repoRoot: string,
  relFile: string,
  sliceIndex: number,
): AttackSurface[] {
  const abs = join(repoRoot, relFile);
  if (!existsSync(abs)) return [];
  const raw = readFileSync(abs, 'utf8');
  const lines = raw.split('\n');
  const fileSha = sha256File(abs);
  const out: AttackSurface[] = [];

  const pathSensitiveApis = new Set<string>();
  let firstPathLine = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const code = stripCommentsAndLiterals(lines[i]!);
    const lineNo = i + 1;

    // 1. JSON.parse 未在近邻 try 块内保护
    if (/\bJSON\.parse\s*\(/.test(code)) {
      const lookback = lines.slice(Math.max(0, i - 25), i + 1).join('\n');
      if (!/\btry\s*\{/.test(lookback)) {
        out.push(
          makeSurface({
            sliceIndex,
            category: 'UNGUARDED_JSON_PARSE',
            severity: 'high',
            file: relFile,
            line: lineNo,
            endLine: lineNo,
            anchorKey: `json-parse:${lineNo}`,
            summary: `第 ${lineNo} 行 JSON.parse() 未发现外层 try/catch 保护, 损坏 JSON 将裸抛异常`,
            suggestedProbe: `向 ${relFile} 对应输入传入截断/畸形 JSON "{broken" 验证优雅报错而非裸栈`,
            fileSha256: fileSha,
          }),
        );
      }
    }

    // 2. 静默吞错 catch (不含明显预期注释)
    if (/\bcatch\b/.test(code)) {
      const win = lines.slice(i, Math.min(lines.length, i + 4)).join(' ');
      if (
        /catch\s*(?:\([^)]*\))?\s*\{\s*(?:return(?:\s+(?:undefined|null|false|\[\]))?\s*;?)?\s*\}/.test(
          win,
        )
      ) {
        out.push(
          makeSurface({
            sliceIndex,
            category: 'SILENT_CATCH',
            severity: 'medium',
            file: relFile,
            line: lineNo,
            endLine: Math.min(lines.length, lineNo + 2),
            anchorKey: `silent-catch:${lineNo}`,
            summary: `第 ${lineNo} 行存在空/静默返回 catch 块, 需实证是否会吞掉损坏状态文件或真实 I/O 异常`,
            suggestedProbe: `在隔离沙箱构造损坏文件或权限错误触发 ${relFile}:${lineNo} 的 catch 分支, 验证是否静默绕过安全校验`,
            fileSha256: fileSha,
          }),
        );
      }
    }

    // 3. 路径/软链/破坏性 FS API 敏感点 (每文件聚合 1 条防刷屏)
    for (const api of [
      'realpathSync',
      'readlinkSync',
      'symlinkSync',
      'rmSync',
      'unlinkSync',
    ]) {
      if (new RegExp(`\\b${api}\\s*\\(`).test(code)) {
        pathSensitiveApis.add(api);
        if (firstPathLine === 0) firstPathLine = lineNo;
      }
    }

    // 4. existsSync 后直接读目录/拷贝而未校验文件类型
    if (/\bexistsSync\s*\(/.test(code)) {
      const ahead = lines.slice(i, Math.min(lines.length, i + 6)).join('\n');
      if (
        /\b(?:readdirSync|copyFileSync)\s*\(/.test(ahead) &&
        !/\b(?:isFile|isDirectory|lstatSync|statSync)\s*\(/.test(ahead)
      ) {
        out.push(
          makeSurface({
            sliceIndex,
            category: 'UNCHECKED_FS_TYPE',
            severity: 'medium',
            file: relFile,
            line: lineNo,
            endLine: Math.min(lines.length, lineNo + 5),
            anchorKey: `exists-no-stat:${lineNo}`,
            summary: `第 ${lineNo} 行 existsSync 后直接调用 readdirSync/copyFileSync 且未校验 isFile/isDirectory, 遇类型错位或悬空软链可能抛 EISDIR/ENOTDIR`,
            suggestedProbe: `在沙箱用同名文件冒充目录或悬空软链调用 ${relFile}:${lineNo} 所在路径验证容错`,
            fileSha256: fileSha,
          }),
        );
      }
    }

    // 5. 跨平台红线: HOME ?? USERPROFILE 或 ComSpec ?? 未处理空串与大小写回退
    if (
      (/process\.env\.HOME\s*\?\?\s*process\.env\.USERPROFILE/.test(code) ||
        /\bComSpec\s*\?\?/.test(code)) &&
      !code.includes('.trim()')
    ) {
      out.push(
        makeSurface({
          sliceIndex,
          category: 'CROSS_PLATFORM_REDLINE',
          severity: 'high',
          file: relFile,
          line: lineNo,
          endLine: lineNo,
          anchorKey: `env-empty-fallback:${lineNo}`,
          summary: `第 ${lineNo} 行使用 ?? 回退 HOME/ComSpec 未处理空串 "" 或大小写变体 (COMSPEC), Windows CI 下易失效`,
          suggestedProbe: `设置空串环境变量与大小写变体实测 ${relFile}:${lineNo} 的回退逻辑`,
          fileSha256: fileSha,
        }),
      );
    }

    // 5b. 跨平台红线: Windows cmd.exe / ComSpec 传 /c 未启 windowsVerbatimArguments
    if (/\[\s*['"]\/c['"]\s*,/.test(lines[i]!)) {
      const winCtx = lines
        .slice(Math.max(0, i - 8), Math.min(lines.length, i + 18))
        .join('\n');
      if (
        /\b(?:cmd\.exe|ComSpec|COMSPEC|shellBin|shellArgs|win32)\b/i.test(
          winCtx,
        ) &&
        !/\bwindowsVerbatimArguments\s*:\s*true\b/.test(winCtx)
      ) {
        out.push(
          makeSurface({
            sliceIndex,
            category: 'CROSS_PLATFORM_REDLINE',
            severity: 'high',
            file: relFile,
            line: lineNo,
            endLine: Math.min(lines.length, lineNo + 8),
            anchorKey: `win32-cmd-verbatim:${lineNo}`,
            summary: `第 ${lineNo} 行向 cmd.exe/ComSpec 传递 ['/c', ...] 但未启用 /d /s /c + windowsVerbatimArguments: true, Windows 下双引号会被转义为 \\" 导致命令静默失效`,
            suggestedProbe: `以 platform='win32' 实测含双引号的命令字符串是否经 /d /s /c + windowsVerbatimArguments: true 透传`,
            fileSha256: fileSha,
          }),
        );
      }
    }

    // 6. 跨平台红线: spawnSync / execFileSync 缺 timeout / stdio / Windows shell
    if (/\b(?:spawnSync|execFileSync)\s*\(/.test(code)) {
      const ahead = collectCallWindow(lines, i);
      const missingTimeout = !/\btimeout\s*:/.test(ahead);
      const missingStdio = !/\bstdio\s*:/.test(ahead);
      const npmNoShell =
        /\bspawnSync\s*\(\s*['"](?:npm|npx)['"]/.test(lines[i]!) &&
        !/\bshell\s*:/.test(ahead);
      if (missingTimeout || missingStdio || npmNoShell) {
        const gaps: string[] = [];
        if (missingTimeout) gaps.push('缺 timeout');
        if (missingStdio) gaps.push('缺非交互 stdio');
        if (npmNoShell) gaps.push('npm/npx 缺 Windows shell 兼容');
        out.push(
          makeSurface({
            sliceIndex,
            category: 'CROSS_PLATFORM_REDLINE',
            severity: 'high',
            file: relFile,
            line: lineNo,
            endLine: Math.min(lines.length, lineNo + 6),
            anchorKey: `spawn-guard:${lineNo}`,
            summary: `第 ${lineNo} 行子进程调用违反跨平台 CI 红线 (${gaps.join(', ')})`,
            suggestedProbe: `检查并实测 ${relFile}:${lineNo} 的子进程调用在非交互 stdin 与超时下的退出行为`,
            fileSha256: fileSha,
          }),
        );
      }
    }
  }

  if (pathSensitiveApis.size > 0) {
    const apiList = [...pathSensitiveApis].sort().join(', ');
    out.push(
      makeSurface({
        sliceIndex,
        category: 'PATH_SYMLINK_BOUNDARY',
        severity: 'high',
        file: relFile,
        line: firstPathLine,
        endLine: firstPathLine,
        anchorKey: `path-boundary:${apiList}`,
        summary: `文件含高危路径/软链/删改原语 (${apiList}), 须用可执行对抗探针验证 ../、反斜杠、Windows 盘符与多跳相对软链逃逸`,
        suggestedProbe: `构造临时仓外软链目录 + 相对悬空软链 + 反斜杠穿越输入, 实测 ${relFile} 是否 100% 硬拒`,
        fileSha256: fileSha,
      }),
    );
  }

  return out;
}

function scanTestFileSurfaces(
  repoRoot: string,
  relFile: string,
  sliceIndex: number,
): AttackSurface[] {
  const abs = join(repoRoot, relFile);
  if (!existsSync(abs)) return [];
  const raw = readFileSync(abs, 'utf8');
  const fileSha = sha256File(abs);
  const out: AttackSurface[] = [];

  if (/\bspawnSync\s*\(/.test(raw) && !/\},\s*\d[\d_]*\s*\)/.test(raw)) {
    const lineIdx = raw.split('\n').findIndex((l) => l.includes('spawnSync'));
    const lineNo = lineIdx >= 0 ? lineIdx + 1 : 1;
    out.push(
      makeSurface({
        sliceIndex,
        category: 'CROSS_PLATFORM_REDLINE',
        severity: 'medium',
        file: relFile,
        line: lineNo,
        endLine: lineNo,
        anchorKey: 'test-subprocess-timeout',
        summary: `测试文件派生子进程 (spawnSync) 但未检测到显式单测超时参数 (如 30_000), CI 冷启动 VM 下易触发默认 5000ms 偶发超时`,
        suggestedProbe: `核查 ${relFile} 所有派生子进程的 test() 用例是否声明 >= 20_000ms 超时与全套隔离家目录环境变量`,
        fileSha256: fileSha,
      }),
    );
  }
  return out;
}

function scanDocContractDrift(
  repoRoot: string,
  targetRel: string,
  allFiles: readonly string[],
  lastSliceIndex: number,
): AttackSurface[] {
  const contractFile = allFiles.find((f) => f.endsWith('/cli-contract.ts'));
  const mdFiles = allFiles.filter((f) => f.endsWith('.md'));
  if (contractFile === undefined || mdFiles.length === 0) return [];

  const contractAbs = join(repoRoot, contractFile);
  const contractText = readFileSync(contractAbs, 'utf8');
  const blockMatch = contractText.match(
    /CLI_COMMAND_SPECS[\s\S]*?=\s*\{([\s\S]*?)\n\};/,
  );
  if (blockMatch === null) return [];

  const registeredCmds: string[] = [];
  for (const m of blockMatch[1]!.matchAll(
    /^\s{2}(?:'([a-z0-9-]+)'|([a-z0-9-]+))\s*:\s*\{/gm,
  )) {
    const cmd = m[1] ?? m[2];
    if (cmd !== undefined) registeredCmds.push(cmd);
  }
  if (registeredCmds.length === 0) return [];

  const combinedDocs = mdFiles
    .map((f) => readFileSync(join(repoRoot, f), 'utf8'))
    .join('\n');
  const missingInDocs = registeredCmds.filter(
    (cmd) =>
      !new RegExp(`\\b${cmd.replaceAll('-', '\\-')}\\b`).test(combinedDocs),
  );
  if (missingInDocs.length === 0) return [];

  return [
    makeSurface({
      sliceIndex: lastSliceIndex,
      category: 'DOC_CONTRACT_DRIFT',
      severity: 'high',
      file: contractFile,
      line: 1,
      endLine: 1,
      anchorKey: `doc-drift:${missingInDocs.sort().join(',')}`,
      summary: `CLI 注册表命令在 ${targetRel} 文档 (*.md) 中缺漏覆盖: ${missingInDocs.join(', ')}`,
      suggestedProbe: `核对 ${contractFile} 与 ${mdFiles.join(', ')} 确保全部子命令与旗标双向同源`,
      fileSha256: sha256File(contractAbs),
    }),
  ];
}

/** 对目标执行全量或单切片确定性攻击面扫描 */
export function scanAttackSurfaces(
  meta: TargetMetadata,
  slices: readonly SlicePlan[],
  allFiles: readonly string[],
  options: ScanSurfaceOptions = {},
): AttackSurface[] {
  const targetSlices =
    options.onlySlice !== undefined
      ? slices.filter((s) => s.sliceIndex === options.onlySlice)
      : [...slices];

  const uncoveredByFile =
    options.includeCoverage !== false && meta.totalTestFiles > 0
      ? collectLcovCoverage(meta.repoRoot, meta.targetRel)
      : new Map<string, UncoveredBlock[]>();

  const surfaces: AttackSurface[] = [];
  const seenIds = new Set<string>();
  const pushUnique = (item: AttackSurface): void => {
    if (seenIds.has(item.id)) return;
    seenIds.add(item.id);
    surfaces.push(item);
  };

  for (const slice of targetSlices) {
    for (const prodRel of slice.sourceFiles) {
      for (const s of scanProdFileSurfaces(
        meta.repoRoot,
        prodRel,
        slice.sliceIndex,
      )) {
        pushUnique(s);
      }
      const blocks = uncoveredByFile.get(prodRel) ?? [];
      const fileSha = sha256File(join(meta.repoRoot, prodRel));
      for (const b of blocks) {
        pushUnique(
          makeSurface({
            sliceIndex: slice.sliceIndex,
            category: 'UNCOVERED_RANGE',
            severity: b.zeroCount >= 10 ? 'high' : 'medium',
            file: prodRel,
            line: b.startLine,
            endLine: b.endLine,
            anchorKey: `uncovered:${b.startLine}-${b.endLine}`,
            summary: `LCOV 实测未覆盖连续区间 ${prodRel}:${b.startLine}-${b.endLine} (共 ${b.zeroCount} 行零命中), 存在盲区分支或边界漏洞`,
            suggestedProbe: `精读 ${prodRel}:${b.startLine}-${b.endLine} 并构造可执行对抗探针命中该分支`,
            fileSha256: fileSha,
          }),
        );
      }
    }
    for (const testRel of slice.testFiles) {
      if (!isTestFile(testRel)) continue;
      for (const s of scanTestFileSurfaces(
        meta.repoRoot,
        testRel,
        slice.sliceIndex,
      )) {
        pushUnique(s);
      }
    }
  }

  const lastSliceIdx = slices[slices.length - 1]?.sliceIndex ?? 1;
  if (
    options.includeCliFuzz !== false &&
    meta.cliEntryRel !== null &&
    (options.onlySlice === undefined ||
      targetSlices.some(
        (s) =>
          s.sourceFiles.includes(meta.cliEntryRel!) ||
          s.sliceIndex === lastSliceIdx,
      ))
  ) {
    const cliSliceIdx =
      slices.find((s) => s.sourceFiles.includes(meta.cliEntryRel!))
        ?.sliceIndex ?? lastSliceIdx;
    for (const s of runCliFuzzProbes(
      meta.repoRoot,
      meta.cliEntryRel,
      cliSliceIdx,
    )) {
      pushUnique(s);
    }
  }

  if (options.onlySlice === undefined || options.onlySlice === lastSliceIdx) {
    for (const s of scanDocContractDrift(
      meta.repoRoot,
      meta.targetRel,
      allFiles,
      lastSliceIdx,
    )) {
      pushUnique(s);
    }
  }

  const sevRank: Record<SurfaceSeverity, number> = {
    high: 0,
    medium: 1,
    low: 2,
  };
  return surfaces.sort(
    (a, b) =>
      a.sliceIndex - b.sliceIndex ||
      sevRank[a.severity] - sevRank[b.severity] ||
      a.file.localeCompare(b.file) ||
      a.line - b.line ||
      a.id.localeCompare(b.id),
  );
}
