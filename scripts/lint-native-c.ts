/**
 * 原生 C11 代码格式化与静态分析统一入口 (`packages/fan/native/`):
 * 沉淀 `clang-format` (按 `packages/fan/native/.clang-format` 统一版式) 与
 * `clang --analyze` (Clang Static Analyzer + `-std=c11 -Wall -Wextra -Werror`) 进仓库工程链。
 *
 * 跨平台与模板兼容口径:
 * - 目录 `packages/fan/native` 不存在时 (如 `create-clis` 生成的新仓) 静默跳过并返回 0;
 * - 非 macOS 平台缺少 Apple IOKit/CoreFoundation 头文件且宿主机 LLVM 主版本常与 Xcode CLT 不一致,
 *   故静默跳过并返回 0 (远端 CI 由 `verify-macos` 物理守卫);
 * - macOS 平台通过 `xcrun --find` 或 `PATH` 定位 `clang-format` 与 `clang`, 完整执行两道闸门。
 *
 * 用法:
 *   bun scripts/lint-native-c.ts [--check | --lint | --format | --fix | --format-check]
 */
import { spawnSync } from 'node:child_process';
import { existsSync, readdirSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';

export type NativeCMode = 'check' | 'lint' | 'format' | 'format-check';

export interface NativeCFiles {
  formatTargets: string[];
  analyzeTargets: string[];
}

export interface NativeCResult {
  ok: boolean;
  skipped: boolean;
  skipReason?: string;
  messages: string[];
}

const DEFAULT_REPO_ROOT = resolve(import.meta.dir, '..');
const NATIVE_REL_DIR = join('packages', 'fan', 'native');

/** 解析命令行模式旗标 */
export function parseNativeCMode(argv: readonly string[]): NativeCMode {
  for (const arg of argv) {
    if (arg === '--format' || arg === '--fix') return 'format';
    if (arg === '--format-check') return 'format-check';
    if (arg === '--lint') return 'lint';
    if (arg === '--check') return 'check';
    if (arg === '--help' || arg === '-h') {
      process.stdout.write(
        '用法: bun scripts/lint-native-c.ts [--check | --lint | --format | --fix | --format-check]\n',
      );
      process.exit(0);
    }
    throw new Error(`未知参数: ${arg}`);
  }
  return 'check';
}

/** 收集原生 C 源码与头文件清单 (排除构建产物 bin/) */
export function collectNativeCFiles(nativeDir: string): NativeCFiles {
  const formatTargets: string[] = [];
  const analyzeTargets: string[] = [];
  if (!existsSync(nativeDir)) return { formatTargets, analyzeTargets };

  for (const entry of readdirSync(nativeDir, { withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const abs = join(nativeDir, entry.name);
    if (entry.name.endsWith('.c')) {
      formatTargets.push(abs);
      analyzeTargets.push(abs);
    } else if (entry.name.endsWith('.h')) {
      formatTargets.push(abs);
    }
  }

  const testsDir = join(nativeDir, 'tests');
  if (existsSync(testsDir)) {
    for (const entry of readdirSync(testsDir, { withFileTypes: true })) {
      if (!entry.isFile()) continue;
      if (entry.name.endsWith('.c') || entry.name.endsWith('.h')) {
        formatTargets.push(join(testsDir, entry.name));
      }
    }
  }

  formatTargets.sort();
  analyzeTargets.sort();
  return { formatTargets, analyzeTargets };
}

export interface ResolvedTool {
  command: string;
  prefixArgs: string[];
}

/** 定位系统或 Xcode CLT 提供的 clang / clang-format 真实可执行路径 (一次性解析 SDKROOT, 避免逐文件走 xcrun 代理冷启动) */
export function resolveClangTool(
  tool: 'clang' | 'clang-format',
  platform: NodeJS.Platform = process.platform,
): ResolvedTool | null {
  if (platform === 'darwin') {
    const xc = spawnSync('xcrun', ['--find', tool], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
      timeout: 20_000,
    });
    if (xc.status === 0) {
      const found = xc.stdout.trim();
      if (found !== '' && existsSync(found)) {
        if (tool === 'clang') {
          const sdk = spawnSync('xcrun', ['--show-sdk-path'], {
            encoding: 'utf8',
            stdio: ['ignore', 'pipe', 'ignore'],
            timeout: 20_000,
          });
          const sdkPath = sdk.status === 0 ? sdk.stdout.trim() : '';
          return {
            command: found,
            prefixArgs:
              sdkPath !== '' && existsSync(sdkPath)
                ? ['-isysroot', sdkPath]
                : [],
          };
        }
        return { command: found, prefixArgs: [] };
      }
    }
  }
  const probe = spawnSync(tool, ['--version'], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'ignore'],
    timeout: 20_000,
  });
  return probe.status === 0 ? { command: tool, prefixArgs: [] } : null;
}

function runFormatStep(
  clangFormat: ResolvedTool,
  targets: readonly string[],
  writeInPlace: boolean,
  repoRoot: string,
): { ok: boolean; messages: string[] } {
  if (targets.length === 0) return { ok: true, messages: [] };
  const args = [
    ...clangFormat.prefixArgs,
    ...(writeInPlace
      ? ['-style=file', '-i', ...targets]
      : ['-style=file', '--dry-run', '--Werror', ...targets]),
  ];
  const res = spawnSync(clangFormat.command, args, {
    cwd: repoRoot,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 30_000,
  });
  if (res.status === 0) {
    const verb = writeInPlace ? '已格式化' : '格式检查通过';
    return {
      ok: true,
      messages: [`clang-format ${verb} (${targets.length} 份 C/H 文件)`],
    };
  }
  const detail = [res.stdout.trim(), res.stderr.trim()]
    .filter((s) => s !== '')
    .join('\n');
  return {
    ok: false,
    messages: [
      `clang-format 检查未通过 (运行 bun run format:c 修复):\n${detail}`,
    ],
  };
}

function runAnalyzeStep(
  clang: ResolvedTool,
  targets: readonly string[],
  repoRoot: string,
): { ok: boolean; messages: string[] } {
  const failures: string[] = [];
  for (const file of targets) {
    const rel = relative(repoRoot, file).replaceAll('\\', '/');
    const res = spawnSync(
      clang.command,
      [
        ...clang.prefixArgs,
        '--analyze',
        '-Xanalyzer',
        '-analyzer-output=text',
        '-std=c11',
        '-Wall',
        '-Wextra',
        '-Werror',
        file,
        '-o',
        '/dev/null',
      ],
      {
        cwd: repoRoot,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 60_000,
      },
    );
    const output = [res.stdout.trim(), res.stderr.trim()]
      .filter((s) => s !== '')
      .join('\n');
    if (res.status !== 0 || /\b(warning|error):/i.test(output)) {
      failures.push(`${rel}:\n${output || `exit ${String(res.status)}`}`);
    }
  }
  if (failures.length > 0) {
    return {
      ok: false,
      messages: [`clang --analyze 检出问题:\n${failures.join('\n\n')}`],
    };
  }
  return {
    ok: true,
    messages: [`clang --analyze 零告警通过 (${targets.length} 份 C 源文件)`],
  };
}

/** 执行 C11 格式化/静态分析主流程 */
export function runNativeCCheck(options: {
  mode: NativeCMode;
  repoRoot?: string;
  platform?: NodeJS.Platform;
}): NativeCResult {
  const repoRoot = options.repoRoot ?? DEFAULT_REPO_ROOT;
  const platform = options.platform ?? process.platform;
  const nativeDir = join(repoRoot, NATIVE_REL_DIR);
  if (!existsSync(nativeDir)) {
    return {
      ok: true,
      skipped: true,
      skipReason: `未检测到 ${NATIVE_REL_DIR}, 跳过原生 C 检查`,
      messages: [],
    };
  }
  if (platform !== 'darwin') {
    return {
      ok: true,
      skipped: true,
      skipReason: `非 macOS 环境 (${platform}), 跳过 AppleSMC 原生 C11 门禁 (由 macos-latest 守卫)`,
      messages: [],
    };
  }

  const { formatTargets, analyzeTargets } = collectNativeCFiles(nativeDir);
  const messages: string[] = [];
  let ok = true;

  const needFormat =
    options.mode === 'format' ||
    options.mode === 'format-check' ||
    options.mode === 'check';
  const needAnalyze = options.mode === 'lint' || options.mode === 'check';

  if (needFormat) {
    const cf = resolveClangTool('clang-format', platform);
    if (cf === null) {
      return {
        ok: false,
        skipped: false,
        messages: [
          'macOS 未找到 clang-format (请安装 Xcode Command Line Tools: xcode-select --install)',
        ],
      };
    }
    const r = runFormatStep(
      cf,
      formatTargets,
      options.mode === 'format',
      repoRoot,
    );
    messages.push(...r.messages);
    if (!r.ok) ok = false;
  }

  if (needAnalyze) {
    const clang = resolveClangTool('clang', platform);
    if (clang === null) {
      return {
        ok: false,
        skipped: false,
        messages: [
          'macOS 未找到 clang (请安装 Xcode Command Line Tools: xcode-select --install)',
        ],
      };
    }
    const r = runAnalyzeStep(clang, analyzeTargets, repoRoot);
    messages.push(...r.messages);
    if (!r.ok) ok = false;
  }

  return { ok, skipped: false, messages };
}

function main(): void {
  let mode: NativeCMode;
  try {
    mode = parseNativeCMode(process.argv.slice(2));
  } catch (err) {
    process.stderr.write(
      `${err instanceof Error ? err.message : String(err)}\n`,
    );
    process.exit(2);
  }
  const result = runNativeCCheck({ mode });
  if (result.skipped) {
    process.stdout.write(`${result.skipReason}\n`);
    return;
  }
  for (const msg of result.messages) {
    if (result.ok) process.stdout.write(`${msg}\n`);
    else process.stderr.write(`${msg}\n`);
  }
  if (!result.ok) {
    process.exit(1);
  }
  process.stdout.write('原生 C11 门禁全绿 ✓\n');
}

if (import.meta.main) main();
