/**
 * CLI 启动器单源模板 (`bin/<binName>`, `bin/<binName>.cmd`, `bin/<binName>.d.mts`, `bin/bunfig.toml`):
 * 全仓所有 CLI 包及脚手架生成包均由本模块与 `launcher-mjs-template.ts` 唯一定型,
 * 严禁手工复制改写五套启动器; 漂移由 `lint:cli` (`scripts/lint-cli-contracts.ts`) 物理拦截。
 */
import { renderNodeMjsLauncher } from './launcher-mjs-template.ts';
import type { WorkspacePackage } from './workspace.ts';

export interface LauncherSpec {
  /** npm 包名 (如 @scope/tool-cli 或 create-tool) */
  pkgName: string;
  /** 相对仓库根的包目录 (如 packages/tool-cli) */
  pkgDir: string;
  /** 暴露的 bin 命令名 (如 tool) */
  binName: string;
  /** dist/ 下的入口文件名 (如 cli.js) */
  cliFile: string;
  /** 缺少 dist 产物时是否回退 src/cli.ts (有构建期 assets 的工具应为 false) */
  sourceFallback: boolean;
}

export interface GeneratedLauncherFile {
  relPath: string;
  content: string;
  executable: boolean;
}

const DIST_OUTFILE_RE = /--outfile=dist\/([^\s"']+)/;

/** 从工作区包清单确定性推导启动器规格 */
export function deriveLauncherSpec(
  pkg: WorkspacePackage,
  binName: string,
): LauncherSpec {
  const scripts = pkg.manifest.scripts as Record<string, unknown> | undefined;
  const buildCmd = typeof scripts?.build === 'string' ? scripts.build : '';
  const match = DIST_OUTFILE_RE.exec(buildCmd);
  const cliFile = match !== null ? match[1]! : 'cli.js';
  const launcherCfg = pkg.manifest.clisLauncher as
    Record<string, unknown> | undefined;
  const sourceFallback = launcherCfg?.sourceFallback !== false;
  return {
    pkgName: pkg.name,
    pkgDir: pkg.dir,
    binName,
    cliFile,
    sourceFallback,
  };
}

/** 生成 POSIX shell 启动器 (`bin/<binName>`) */
export function renderPosixShLauncher(spec: LauncherSpec): string {
  const { binName } = spec;
  return [
    '#!/bin/sh',
    `# ${binName} 启动器 (POSIX): 仅从绝对 PATH 目录安全挑选运行时 (Bun 优先, 其次 Node) 后交给 bin/${binName}.mjs。`,
    '# - 清空 CDPATH 防切目录; 循环 readlink 解析符号链接 (40 跳上限防死循环)',
    '# - 仅扫描 PATH 中 `/` 开头绝对目录, 跳过空段与相对目录防当前目录 ./bun 劫持',
    '# - 选中 Bun 时强制附加 --config="$root/bin/bunfig.toml" --no-env-file 并透传 CLIS_BUN_ISOLATED=1',
    '',
    'CDPATH=',
    'target=$0',
    'hops=0',
    'while [ -L "$target" ]; do',
    '  hops=$((hops + 1))',
    '  if [ "$hops" -gt 40 ]; then',
    `    echo "${binName}: 符号链接解析超过 40 跳上限, 已中止" >&2`,
    '    exit 1',
    '  fi',
    '  link=$(readlink "$target" 2>/dev/null) || break',
    '  case "$link" in',
    '    /*) target=$link ;;',
    '    *) target="$(dirname "$target")/$link" ;;',
    '  esac',
    'done',
    'root=$(CDPATH= cd -- "$(dirname "$target")/.." && pwd)',
    '',
    'find_abs_exec() {',
    '  cmd=$1',
    '  rest="${PATH:-}:"',
    '  while [ -n "$rest" ]; do',
    '    dir=${rest%%:*}',
    '    rest=${rest#*:}',
    '    case "$dir" in',
    '      /*)',
    '        cand="${dir%/}/$cmd"',
    '        if [ -f "$cand" ] && [ -x "$cand" ]; then',
    '          printf \'%s\\n\' "$cand"',
    '          return 0',
    '        fi',
    '        ;;',
    '    esac',
    '  done',
    '  return 1',
    '}',
    '',
    'export CLIS_ENTRY_ARGV1="$0"',
    '',
    'if bun_bin=$(find_abs_exec bun); then',
    '  if [ ! -f "$root/bin/bunfig.toml" ]; then',
    `    echo "${binName}: 缺少启动器隔离配置 (bin/bunfig.toml), 为防工作目录 bunfig.toml 劫持已拒绝执行" >&2`,
    '    exit 1',
    '  fi',
    '  unset BUN_OPTIONS BUN_INSPECT_PRELOAD',
    '  export CLIS_BUN_ISOLATED=1',
    '  if [ "${1:-}" = "--" ]; then',
    '    set -- -- "$@"',
    '  fi',
    `  exec "$bun_bin" --config="$root/bin/bunfig.toml" --no-env-file "$root/bin/${binName}.mjs" "$@"`,
    'fi',
    '',
    'if node_bin=$(find_abs_exec node); then',
    `  exec "$node_bin" "$root/bin/${binName}.mjs" "$@"`,
    'fi',
    '',
    `echo "${binName}: bun or node not found in PATH" >&2`,
    'exit 1',
    '',
  ].join('\n');
}

/** 生成 Windows 批处理启动器 (`bin/<binName>.cmd`) */
export function renderWin32CmdLauncher(spec: LauncherSpec): string {
  const { binName } = spec;
  return [
    '@echo off',
    `rem ${binName} 启动器 (Windows): 挑选运行时 (Bun 优先, 其次 Node) 后启动真实入口。`,
    'rem 全程只用单行 if 判定 (不用标签与括号块), 防回退 Node 时误传 Bun 参数。',
    'rem 使用 for 的 PATH 展开修饰符 (仅在 PATH 条目内查找, 避免 cmd 默认优先搜索当前工作目录)。',
    'setlocal',
    'set "ROOT=%~dp0.."',
    `set "ENTRY=%ROOT%\\bin\\${binName}.mjs"`,
    'set "BUNFIG=%ROOT%\\bin\\bunfig.toml"',
    'set "RUNNER="',
    'set "IS_BUN="',
    '',
    'for %%I in (bun.com bun.exe) do if not defined RUNNER set "RUNNER=%%~$PATH:I"',
    'if defined RUNNER set "IS_BUN=1"',
    'if defined IS_BUN set "CLIS_BUN_ISOLATED=1"',
    'if not defined RUNNER for %%I in (node.com node.exe) do if not defined RUNNER set "RUNNER=%%~$PATH:I"',
    '',
    `if not defined RUNNER echo ${binName}: bun or node not found in PATH 1>&2`,
    'if not defined RUNNER exit /b 1',
    '',
    `if defined IS_BUN if not exist "%BUNFIG%" echo ${binName}: missing bin/bunfig.toml 1>&2`,
    'if defined IS_BUN if not exist "%BUNFIG%" exit /b 1',
    '',
    'rem Bun 恒定剥离脚本名后的首个 --, 无条件补垫一个 -- 可免检 %~1 (杜绝含内部双引号首参数触发 cmd.exe 引号奇偶反转注入)。',
    'set "CLIS_ENTRY_ARGV1=%~f0"',
    'if defined IS_BUN set "BUN_OPTIONS="',
    'if defined IS_BUN set "BUN_INSPECT_PRELOAD="',
    'if defined IS_BUN "%RUNNER%" "--config=%BUNFIG%" --no-env-file "%ENTRY%" -- %*',
    'if not defined IS_BUN "%RUNNER%" "%ENTRY%" %*',
    'exit /b %errorlevel%',
    '',
  ].join('\n');
}

/** 生成启动器隔离 Bun 配置 (`bin/bunfig.toml`) */
export function renderBunfigToml(): string {
  return [
    '# 启动器运行时隔离配置 (单源统一生成):',
    '# 1. 禁止读取调用方工作目录的 .env* 环境变量文件;',
    '# 2. 清空 preload, 防止当前目录 bunfig.toml 注入任意预加载脚本。',
    'env = false',
    'preload = []',
    '',
  ].join('\n');
}

/** 生成启动器 TypeScript 声明投影 (`bin/<binName>.d.mts`) */
export function renderMjsDts(spec: LauncherSpec): string {
  const { binName } = spec;
  return [
    '/**',
    ` * bin/${binName}.mjs 的类型投影: 分发入口是纯 JS (node 直跑, 不进 tsc 编译面),`,
    ' * 此声明供单测带类型地导入导出函数; 签名与单源启动器模板保持同步。',
    ' */',
    'export declare const isSupportedNodeVersion: (rawVersion: unknown) => boolean;',
    '',
    'export declare const available: (',
    '  command: string,',
    '  timeoutMs?: number,',
    ') => boolean;',
    '',
    'export declare const resolveWin32Executables: (',
    '  name: string,',
    '  pathEnv: string,',
    '  fileProbe: (candidate: string) => boolean,',
    ') => string[];',
    '',
    'export declare const resolvePosixExecutables: (',
    '  name: string,',
    '  pathEnv: string,',
    '  fileProbe: (candidate: string) => boolean,',
    ') => string[];',
    '',
    'export declare const pickRuntime: (options?: {',
    '  platform?: NodeJS.Platform;',
    '  pathEnv?: string;',
    '  fileProbe?: (candidate: string) => boolean;',
    '  probe?: (command: string) => boolean;',
    '  names?: readonly string[];',
    '}) => string | null;',
    '',
    'export declare const isEntry: (',
    '  entryArg?: string,',
    '  selfUrl?: string,',
    '  platform?: NodeJS.Platform,',
    ') => boolean;',
    '',
  ].join('\n');
}

/** 计算某个 CLI 入口对应的完整生成文件集 */
export function expectedLauncherFiles(
  spec: LauncherSpec,
): GeneratedLauncherFile[] {
  return [
    {
      relPath: `bin/${spec.binName}`,
      content: renderPosixShLauncher(spec),
      executable: true,
    },
    {
      relPath: `bin/${spec.binName}.cmd`,
      content: renderWin32CmdLauncher(spec),
      executable: false,
    },
    {
      relPath: `bin/${spec.binName}.mjs`,
      content: renderNodeMjsLauncher(spec),
      executable: true,
    },
    {
      relPath: `bin/${spec.binName}.d.mts`,
      content: renderMjsDts(spec),
      executable: false,
    },
    {
      relPath: 'bin/bunfig.toml',
      content: renderBunfigToml(),
      executable: false,
    },
  ];
}
