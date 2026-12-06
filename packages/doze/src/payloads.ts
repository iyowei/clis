/**
 * `@iyowei/doze` 内部跨 OS 远端休眠与诊断载荷构造器 (零 I/O, 严禁由 package root 公开暴露)。
 *
 * 安全与跨 Shell 契约:
 * 1. Windows 全部经 `powershell.exe -NoProfile -NonInteractive -EncodedCommand <UTF-16LE Base64>` 投递,
 *    纯 ASCII Base64 免疫 `cmd.exe`/`powershell.exe`/`pwsh`/Git Bash 转义差异, 且命令总长严格 < 7_000 字符
 *    (远低于 `cmd.exe` 8,191 上限); `powrprof.dll` `BOOLEAN` 严格按 1 字节 `byte` 封送, 避免 64 位寄存器高位脏位误判;
 *    子进程载荷使用单引号拼接与整数 `0`/`1`, 杜绝 PowerShell 双引号 `$false` 展开崩溃, 并优先通过
 *    WMI/CIM `Win32_Process::Create` 脱离 Win32-OpenSSH Job Object (不可用时回退 `Start-Process`);
 *    通过 `[Console]::OpenStandardOutput()` 直接输出无 BOM UTF-8 `DOZE_JSON:`, 既解决简中 CP936/GBK 乱码,
 *    又规避 Windows PowerShell 5.1 无 PTY (`ssh -T`) 下赋值 `[Console]::OutputEncoding` 抛出 `ERROR_INVALID_HANDLE`;
 * 2. Linux / macOS 仅经 `sh -c '...'` 投递闭合枚举与有限数值字面量, 脚本体内禁止单引号、反斜杠、感叹号与换行符,
 *    兼容 `sh`/`bash`/`zsh`/`dash`/`fish`/`csh` 等任意远端登录 Shell;
 * 3. 前台校验边界: Windows 同步检验 `SeShutdownPrivilege` (及 `hibernate` 下的 `IsPwrHibernateAllowed`);
 *    Linux 同步检验 `systemctl`/`loginctl` 及 root / `sudo -n -l` 最小权限 / `busctl` logind 权限;
 *    macOS 同步检验 `/usr/bin/pmset` 可执行性并显式拒绝 `--hibernate`; 只读 `doctor` 载荷物理剥离 `SetSuspendState`。
 */
import { DozeError } from './errors.ts';
import { type DozeLocale, loc } from './locale.ts';
import type { DozeMode, DozeOs, DozeOsPreference } from './types.ts';
import { validateDelayMs } from './validate.ts';

/** 公共 Win32 令牌提权片段 (`Pack=4` 对齐 `winnt.h` 与 ARM64) */
const WIN_PRIV_CS_HEAD = [
  'using System;using System.Diagnostics;using System.Runtime.InteropServices;',
  'public static class DozePwr{',
  'struct L{public uint a;public int b;}',
  '[StructLayout(LayoutKind.Sequential,Pack=4)]struct TP{public int c;public L l;public int a;}',
  '[DllImport("advapi32.dll",SetLastError=true)]static extern bool OpenProcessToken(IntPtr h,uint a,out IntPtr t);',
  '[DllImport("advapi32.dll",SetLastError=true,CharSet=CharSet.Unicode)]static extern bool LookupPrivilegeValue(string s,string n,out L l);',
  '[DllImport("advapi32.dll",SetLastError=true)]static extern bool AdjustTokenPrivileges(IntPtr t,bool d,ref TP n,int b,IntPtr p,IntPtr r);',
  '[DllImport("kernel32.dll")]static extern bool CloseHandle(IntPtr h);',
  '[DllImport("powrprof.dll")]static extern byte IsPwrHibernateAllowed();',
  'static int E(){return Marshal.GetLastWin32Error();}',
  'public static int Priv(){IntPtr t;if(!OpenProcessToken(Process.GetCurrentProcess().Handle,40,out t))return E();',
  'try{L l;if(!LookupPrivilegeValue(null,"SeShutdownPrivilege",out l))return E();',
  'var tp=new TP{c=1,l=l,a=2};if(!AdjustTokenPrivileges(t,false,ref tp,0,IntPtr.Zero,IntPtr.Zero))return E();',
  'return E();}finally{CloseHandle(t);}}',
  'public static bool HibOk(){return IsPwrHibernateAllowed()!=0;}',
].join('');

/** 休眠专用 P/Invoke 类 (1 字节 `byte` 封送 `SetSuspendState`) */
const WIN_SLEEP_CS = [
  WIN_PRIV_CS_HEAD,
  '[DllImport("powrprof.dll",SetLastError=true)]static extern byte SetSuspendState(byte h,byte f,byte d);',
  'public static int Go(byte hib){int e=Priv();if(e!=0)return e;if(SetSuspendState(hib,0,0)==0){int x=E();return x!=0?x:-1;}return 0;}',
  '}',
].join('');

/** 只读诊断专用 P/Invoke 类 (物理不包含 `SetSuspendState`, 仅查特权与 S1-S3 / S4 硬件能力) */
const WIN_DOCTOR_CS = [
  WIN_PRIV_CS_HEAD,
  '[DllImport("powrprof.dll")]static extern byte IsPwrSuspendAllowed();',
  'public static bool SusOk(){return IsPwrSuspendAllowed()!=0;}',
  '}',
].join('');

/**
 * 直接向原始 stdout 流写入无 BOM UTF-8 `DOZE_JSON:` 帧:
 * 不调用 `[Console]::OutputEncoding = ...`, 既保持 `powercfg.exe /requests` 按系统 OEM 代码页正确解码为 .NET UTF-16,
 * 又避免 Windows PowerShell 5.1 在无 PTY 管道 (`ssh -T`) 下调用 `SetConsoleOutputCP` 抛出 `ERROR_INVALID_HANDLE`。
 */
const PS_UTF8_JSON =
  'function j($o){$b=[Text.Encoding]::UTF8.GetBytes("DOZE_JSON:"+($o|ConvertTo-Json -Compress)+"`n");$s=[Console]::OpenStandardOutput();$s.Write($b,0,$b.Length);$s.Flush()}';

/**
 * 优先经 WMI/CIM `Win32_Process::Create` 在 `WmiPrvSE.exe` 侧拉起隐藏延时子进程,
 * 脱离 Win32-OpenSSH `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 作业对象; CIM 不可用或返回非 0 时回退 `Start-Process`。
 */
const PS_WIN_DETACH =
  '$ps="$env:SystemRoot\\System32\\WindowsPowerShell\\v1.0\\powershell.exe";' +
  'if(-not(Test-Path $ps)){$ps="powershell.exe"};' +
  '$ag="-NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand $cb";' +
  '$r=-1;try{$r=(Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine="`"$ps`" $ag"}).ReturnValue}catch{};' +
  'if($r -ne 0){Start-Process $ps $ag -WindowStyle Hidden}';

/** 将 PowerShell 脚本编码为 UTF-16LE Base64 (`-EncodedCommand` 标准格式) */
export function encodePowershellCommand(script: string): string {
  return Buffer.from(script, 'utf16le').toString('base64');
}

function wrapPowershellEncodedArgs(script: string): string[] {
  return [
    'powershell.exe',
    '-NoProfile',
    '-NonInteractive',
    '-EncodedCommand',
    encodePowershellCommand(script),
  ];
}

/** 构造 Windows OS 轻量探测参数 (由 `detectRemoteOs` 在 `uname -s` 非 SSH 失败或未识别出已知 OS 后调用) */
export function buildWindowsProbeArgs(): string[] {
  return wrapPowershellEncodedArgs('Write-Output "DOZE_OS=windows"');
}

/** 构造 Windows 远程休眠/深度休眠参数 (前台校验特权与 S4 开关, 单引号拼接子脚本并经 CIM/Start-Process 脱离) */
export function buildWindowsSleepArgs(
  mode: DozeMode,
  delayMs: number,
  locale?: DozeLocale,
): string[] {
  const safeDelay = validateDelayMs(delayMs, locale);
  const hibArg = mode === 'hibernate' ? '1' : '0';
  const modeLabel = mode === 'hibernate' ? 'hibernate' : 'sleep';
  const hibCheck =
    mode === 'hibernate'
      ? 'if(-not [DozePwr]::HibOk()){j(@{ok=$false;code="UNSUPPORTED_MODE"});exit 1};'
      : '';
  const script = [
    "$ErrorActionPreference='Stop'",
    PS_UTF8_JSON,
    `$cs='${WIN_SLEEP_CS}'`,
    `try{Add-Type $cs;$pe=[DozePwr]::Priv();if($pe -ne 0){j(@{ok=$false;code="PERMISSION_DENIED";win32Error=$pe});exit 1};${hibCheck}$ch='Start-Sleep -Milliseconds ${String(safeDelay)};Add-Type '''+$cs+''';[void][DozePwr]::Go(${hibArg})';$cb=[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($ch));${PS_WIN_DETACH};j(@{ok=$true;os="windows";mode="${modeLabel}";delayMs=${String(safeDelay)};dispatched=$true;command="PowrProf.dll::SetSuspendState"})}catch{j(@{ok=$false;code="COMMAND_UNAVAILABLE";message=$_.Exception.Message});exit 1}`,
  ].join(';');
  return wrapPowershellEncodedArgs(script);
}

/** 构造 Windows 严格只读诊断参数 (OEM 解码 `powercfg /requests`, 原始流输出无 BOM UTF-8 `DOZE_JSON:`) */
export function buildWindowsDoctorArgs(): string[] {
  const script = [
    "$ErrorActionPreference='Stop'",
    PS_UTF8_JSON,
    `$cs='${WIN_DOCTOR_CS}'`,
    '$po="";$pok=$false',
    'try{$raw=& powercfg.exe /requests 2>&1;if($LASTEXITCODE -eq 0){$po=($raw -join "`n");$pok=$true}}catch{}',
    'try{Add-Type $cs;$pe=[DozePwr]::Priv();$ho=[DozePwr]::HibOk();$so=[DozePwr]::SusOk();j(@{ok=$true;os="windows";canSleep=($pe -eq 0);privError=$pe;hibernateAllowed=$ho;suspendAllowed=$so;powercfgOk=$pok;powercfgOutput=$po})}catch{j(@{ok=$true;os="windows";canSleep=$false;addTypeError=$_.Exception.Message;powercfgOk=$pok;powercfgOutput=$po})}',
  ].join(';');
  return wrapPowershellEncodedArgs(script);
}

function formatDelaySeconds(delayMs: number, locale?: DozeLocale): string {
  const safe = validateDelayMs(delayMs, locale);
  if (safe === 0) return '0';
  return (safe / 1000).toFixed(1);
}

/** 构造 Linux 远程休眠参数 (零单引号/反斜杠/感叹号/换行, 支持 root、最小权限 `sudo -n -l` 与 logind polkit) */
export function buildLinuxSleepArgs(
  mode: DozeMode,
  delayMs: number,
  locale?: DozeLocale,
): string[] {
  const delaySec = formatDelaySeconds(delayMs, locale);
  const verb = mode === 'hibernate' ? 'hibernate' : 'suspend';
  const logindMethod = mode === 'hibernate' ? 'CanHibernate' : 'CanSuspend';
  const sleepStep = delaySec === '0' ? '' : `sleep ${delaySec}; `;
  const body = [
    'C=""',
    'if command -v systemctl >/dev/null 2>&1; then C=systemctl; elif command -v loginctl >/dev/null 2>&1; then C=loginctl; fi',
    'if [ -z "$C" ]; then echo DOZE_ERR=COMMAND_UNAVAILABLE; exit 1; fi',
    'BIN=$(command -v "$C")',
    'P=""; OK=0',
    `case "$(id -u)" in 0) OK=1 ;; *) if command -v sudo >/dev/null 2>&1 && sudo -n -l "$BIN" ${verb} >/dev/null 2>&1; then P="sudo -n "; OK=1; fi ;; esac`,
    `if [ "$OK" = 0 ] && command -v busctl >/dev/null 2>&1; then ANS=$(busctl --system call org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager ${logindMethod} 2>/dev/null || true); case "$ANS" in *yes*) OK=1 ;; *na*) echo DOZE_ERR=UNSUPPORTED_MODE; exit 1 ;; *no*|*challenge*) echo DOZE_ERR=PERMISSION_DENIED; exit 1 ;; esac; fi`,
    'if [ "$OK" = 0 ]; then echo DOZE_ERR=PERMISSION_DENIED; exit 1; fi',
    `(trap "" HUP; ${sleepStep}$P"$BIN" ${verb}) >/dev/null 2>&1 </dev/null & echo DOZE_OK=1; echo "DOZE_CMD=$P$C ${verb}"`,
  ].join('; ');
  return [`sh -c '${body}'`];
}

/** 构造 Linux 严格只读诊断参数 (查 `systemctl`/`loginctl`、最小权限 `sudo -n -l`、logind 能力与 `systemd-inhibit`) */
export function buildLinuxDoctorArgs(): string[] {
  const body = [
    'C=""',
    'if command -v systemctl >/dev/null 2>&1; then C=systemctl; elif command -v loginctl >/dev/null 2>&1; then C=loginctl; fi',
    'echo "DOZE_CMD=$C"',
    'BIN=""; if [ -n "$C" ]; then BIN=$(command -v "$C"); fi',
    'case "$(id -u)" in 0) echo DOZE_ROOT=1 ;; *) echo DOZE_ROOT=0 ;; esac',
    'if [ -n "$BIN" ] && command -v sudo >/dev/null 2>&1 && sudo -n -l "$BIN" suspend >/dev/null 2>&1; then echo DOZE_SUDO_SUSPEND=1; else echo DOZE_SUDO_SUSPEND=0; fi',
    'if [ -n "$BIN" ] && command -v sudo >/dev/null 2>&1 && sudo -n -l "$BIN" hibernate >/dev/null 2>&1; then echo DOZE_SUDO_HIBERNATE=1; else echo DOZE_SUDO_HIBERNATE=0; fi',
    'if command -v busctl >/dev/null 2>&1; then S=$(busctl --system call org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager CanSuspend 2>/dev/null || true); H=$(busctl --system call org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager CanHibernate 2>/dev/null || true); echo "DOZE_LOGIND_SUSPEND=$S"; echo "DOZE_LOGIND_HIBERNATE=$H"; fi',
    'if [ -r /sys/power/state ]; then echo "DOZE_POWER_STATE=$(cat /sys/power/state 2>/dev/null || true)"; fi',
    'if command -v systemd-inhibit >/dev/null 2>&1; then echo DOZE_INHIBIT_OK=1; echo DOZE_BLOCKERS_BEGIN; systemd-inhibit --list --no-legend --mode=block 2>/dev/null || true; echo DOZE_BLOCKERS_END; else echo DOZE_INHIBIT_OK=0; fi',
  ].join('; ');
  return [`sh -c '${body}'`];
}

/** 构造 macOS 远程休眠参数 (仅支持 `sleep`; `--hibernate` 直接报错拒绝) */
export function buildMacosSleepArgs(
  mode: DozeMode,
  delayMs: number,
  locale?: DozeLocale,
): string[] {
  if (mode === 'hibernate') {
    throw new DozeError(
      'UNSUPPORTED_MODE',
      loc(
        locale,
        'macOS 不支持远程一次性深度休眠 (--hibernate), 请改用默认睡眠模式 (pmset sleepnow)',
        'macOS does not support one-shot remote hibernation (--hibernate); use standard sleep instead',
      ),
    );
  }
  const delaySec = formatDelaySeconds(delayMs, locale);
  const sleepStep = delaySec === '0' ? '' : `sleep ${delaySec}; `;
  const body = `if [ -x /usr/bin/pmset ]; then (trap "" HUP; ${sleepStep}/usr/bin/pmset sleepnow) >/dev/null 2>&1 </dev/null & echo DOZE_OK=1; echo "DOZE_CMD=/usr/bin/pmset sleepnow"; else echo DOZE_ERR=COMMAND_UNAVAILABLE; exit 1; fi`;
  return [`sh -c '${body}'`];
}

/** 构造 macOS 严格只读诊断参数 (查 `/usr/bin/pmset` 与 `pmset -g assertions`) */
export function buildMacosDoctorArgs(): string[] {
  const body =
    'if [ -x /usr/bin/pmset ]; then echo DOZE_PMSET=1; echo DOZE_BLOCKERS_BEGIN; /usr/bin/pmset -g assertions 2>/dev/null || true; echo DOZE_BLOCKERS_END; else echo DOZE_PMSET=0; fi';
  return [`sh -c '${body}'`];
}

/** 按目标 OS 与模式构造远端休眠命令参数 */
export function buildRemoteSleepArgs(
  os: DozeOs,
  mode: DozeMode,
  delayMs: number,
  locale?: DozeLocale,
): string[] {
  if (os === 'windows') return buildWindowsSleepArgs(mode, delayMs, locale);
  if (os === 'linux') return buildLinuxSleepArgs(mode, delayMs, locale);
  return buildMacosSleepArgs(mode, delayMs, locale);
}

/** 生成人类可读的执行计划摘要 (用于 `dryRun` 预览) */
export function describePlannedCommand(
  os: DozeOsPreference,
  mode: DozeMode,
  delayMs: number,
): string {
  const delayTag =
    delayMs > 0 ? ` (delay ${(delayMs / 1000).toFixed(1)}s)` : ' (immediate)';
  if (os === 'windows') {
    const hib = mode === 'hibernate' ? 'true' : 'false';
    return `PowrProf.dll::SetSuspendState(hibernate=${hib}, disableWakeEvent=false)${delayTag}`;
  }
  if (os === 'linux') {
    const verb = mode === 'hibernate' ? 'hibernate' : 'suspend';
    return `systemctl|loginctl ${verb}${delayTag}`;
  }
  if (os === 'macos') {
    return `/usr/bin/pmset sleepnow${delayTag}`;
  }
  return `auto-detect OS -> ${mode}${delayTag}`;
}
