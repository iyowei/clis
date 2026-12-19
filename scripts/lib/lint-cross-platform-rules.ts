/**
 * 跨平台 CI 红线规则号、人读提示与词法切片公共原语 (由 `lint-cross-platform.ts` 调用)。
 */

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
  | 'macos-pty-eof-echo'
  | 'win32-fsync-readonly-fd'
  | 'test-hook-timeout'
  | 'test-subprocess-timeout'
  | 'no-cross-test-import'
  | 'win32-bare-exec-cwd'
  | 'pwsh-command-args'
  | 'test-runtime-fixed-pid'
  | 'test-sh-naked-shift'
  | 'test-temp-path-posix-style';

export const RULE_MESSAGES: Record<CrossPlatformRuleId, string> = {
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
  'macos-pty-eof-echo':
    'macOS BSD script(1) 伪终端关闭管道瞬间会在换行间回显 "^D\\b\\b"/"^C\\b\\b", 校验 EOF/Ctrl+C 呼吸空行前必须剥除控制回显',
  'win32-fsync-readonly-fd':
    '禁止对只读句柄 openSync(..., "r") 调用 fsyncSync (Windows FlushFileBuffers 要求写权限, 必抛 EPERM); 请改用 openSync(..., "wx"/"w") 写入并在关闭前 fsync',
  'test-hook-timeout':
    '生命周期钩子执行文件系统清理/子进程操作且所在测试含扩展超时或重夹具, 须显式传入 >= 10_000ms 超时参数 (防 CI 并发下命中 Bun 5s 默认钩子超时)',
  'test-subprocess-timeout':
    '测试/夹具中的 spawnSync/execFileSync 超时低于 10_000ms, 冷启动 3~4 核 CI VM 或 macOS xcrun 代理易触发偶发超时, 请设 >= 20_000ms',
  'no-cross-test-import':
    '禁止 *.test.ts 互相 import (Bun 会重复注册并执行被导入测试套件), 请将共享夹具抽离至非 *.test.ts 模块',
  'win32-bare-exec-cwd':
    '生产包源码禁止对外部二进制做裸名 spawn/execFile (Windows CreateProcessW 优先检索 cwd 致任意目录劫持), 请改用 SystemRoot/System32 或严格绝对 PATH 解析',
  'pwsh-command-args':
    'PowerShell -Command 不会将后续 argv 绑定到 $args (而是按空格拼成整段命令文本导致语法错误), 请改用环境变量 ($env:...) 或 -File 传参',
  'test-runtime-fixed-pid':
    '测试禁止向 --runtime-pid 传固定小整数 (macOS/CI runner 上可能真实存在该 PID 导致运行态探测挂满采样窗口), 请改用不可达值如 2147483647 或通过依赖注入隔离',
  'test-sh-naked-shift':
    '测试夹具中的 #!/bin/sh 脚本裸用 shift 在无参数时 (dash) 退出码为 2, 请改用 [ $# -gt 0 ] 等条件守卫包裹',
  'test-temp-path-posix-style':
    '对 mkdtemp 真实临时目录调用 removeTargets/validateTargets 时禁止硬编码 POSIX_STYLE (Windows 路径分隔符不同), 请改用 nativeStyle()',
};

export function stripLineComment(line: string): string {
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

export const stripQuotedStrings = (code: string): string =>
  code
    .replace(/'(?:\\.|[^'\\])*'/g, "''")
    .replace(/"(?:\\.|[^"\\])*"/g, '""')
    .replace(/`(?:\\.|[^`\\])*`/g, '``');

export const hasRuleIgnore = (
  lines: readonly string[],
  idx: number,
  rule: CrossPlatformRuleId,
): boolean => {
  const marker = `xp-lint-ignore: ${rule}`;
  return (
    (lines[idx] ?? '').includes(marker) ||
    (lines[idx - 1] ?? '').includes(marker)
  );
};

export const sliceWindow = (
  lines: readonly string[],
  idx: number,
  before: number,
  after: number,
): string =>
  lines
    .slice(Math.max(0, idx - before), Math.min(lines.length, idx + after))
    .join('\n');
