/**
 * Windows 独立版自卸载延迟清理调度:
 * 解决 Windows 进程自锁无法在退出前删除自身正在执行的私有 `bun.exe` 与 `.cmd` 批处理入口的问题。
 * 经 `cmd.exe /d /s /c "start \"\" /b powershell.exe -EncodedCommand ..."` 派生彻底脱离父 Job Object 的隐藏进程,
 * 全部目标路径经环境变量 + `-LiteralPath` 传递并执行边界与 ReparsePoint 软链穿越防线。
 */
import { spawnSync } from 'node:child_process';
import { realpathSync } from 'node:fs';
import { win32 } from 'node:path';

import { isWithinDir, normalizeSlashes } from './detect.ts';
import { stripWinExtendedPrefix } from './standalone-safety.ts';

/** Windows 延迟清理调度入参 */
export interface DelayedRuntimeCleanupInput {
  binPath?: string;
  binDir?: string;
  runtimeDir?: string;
  dataDir: string;
  pid: number;
  env: NodeJS.ProcessEnv;
  pathExists: (path: string) => boolean;
}

/** Windows 独立版自卸载延迟回收私有 runtime / `.cmd` 入口的调度钩子 */
export type DelayedRuntimeCleanupScheduler = (
  input: DelayedRuntimeCleanupInput,
) => boolean;

const SAFE_EXE_PATH_RE = /^[^\0\r\n"&|<>%^!]+$/;

const WIN32_DELAYED_CLEANUP_SCRIPT = [
  "$ErrorActionPreference = 'SilentlyContinue'",
  '$p = [int]$env:CLIS_CLEANUP_PID',
  '$bp = $env:CLIS_CLEANUP_BIN_PATH',
  '$bd = $env:CLIS_CLEANUP_BIN_DIR',
  '$rt = $env:CLIS_CLEANUP_RUNTIME_DIR',
  '$dd = $env:CLIS_CLEANUP_DATA_DIR',
  'if ($p -gt 0) { Wait-Process -Id $p -Timeout 15 }',
  'if ($bp) { Start-Sleep -Milliseconds 150 }',
  'foreach ($guardRoot in @($dd, $bp)) {',
  '  if (-not $guardRoot) { continue }',
  '  $cur = $guardRoot',
  '  while ($cur) {',
  '    $ci = $null',
  '    try {',
  '      $ci = Get-Item -LiteralPath $cur -Force -ErrorAction Stop',
  '    } catch [System.Management.Automation.ItemNotFoundException] {',
  '      $ci = $null',
  '    } catch {',
  '      exit 0',
  '    }',
  '    if ($null -ne $ci -and ($ci.Attributes -band [IO.FileAttributes]::ReparsePoint)) { exit 0 }',
  '    $parent = Split-Path -Path $cur -Parent',
  '    if (-not $parent -or $parent -eq $cur) { break }',
  '    $cur = $parent',
  '  }',
  '}',
  'for ($i = 0; $i -lt 20; $i++) {',
  '  $pending = $false',
  '  if ($bp -and (Test-Path -LiteralPath $bp -PathType Leaf)) {',
  '    $bi = $null',
  '    try { $bi = Get-Item -LiteralPath $bp -Force -ErrorAction Stop } catch { $bi = $null }',
  '    if ($null -ne $bi -and -not ($bi.Attributes -band [IO.FileAttributes]::ReparsePoint)) {',
  '      Remove-Item -LiteralPath $bp -Force',
  '      if (Test-Path -LiteralPath $bp) { $pending = $true }',
  '    }',
  '  }',
  '  if ($bd -and (Test-Path -LiteralPath $bd -PathType Container)) {',
  '    $bdi = $null',
  '    try { $bdi = Get-Item -LiteralPath $bd -Force -ErrorAction Stop } catch { $bdi = $null }',
  '    if ($null -ne $bdi -and -not ($bdi.Attributes -band [IO.FileAttributes]::ReparsePoint)) {',
  '      if (@(Get-ChildItem -LiteralPath $bd -Force).Count -eq 0) {',
  '        Remove-Item -LiteralPath $bd -Force',
  '      }',
  '    }',
  '  }',
  '  if ($rt -and (Test-Path -LiteralPath $rt)) {',
  '    $ri = $null',
  '    try { $ri = Get-Item -LiteralPath $rt -Force -ErrorAction Stop } catch { $ri = $null }',
  '    $hasReparse = ($null -eq $ri) -or [bool]($ri.Attributes -band [IO.FileAttributes]::ReparsePoint)',
  '    if (-not $hasReparse) {',
  "      $q = New-Object 'System.Collections.Generic.Queue[string]'",
  '      $q.Enqueue($rt)',
  '      while ($q.Count -gt 0 -and -not $hasReparse) {',
  '        $curDir = $q.Dequeue()',
  '        try {',
  '          $children = @(Get-ChildItem -LiteralPath $curDir -Force -ErrorAction Stop)',
  '        } catch {',
  '          $hasReparse = $true',
  '          break',
  '        }',
  '        foreach ($ent in $children) {',
  '          if ($ent.Attributes -band [IO.FileAttributes]::ReparsePoint) {',
  '            $hasReparse = $true',
  '            break',
  '          }',
  '          if ($ent.PSIsContainer) { $q.Enqueue($ent.FullName) }',
  '        }',
  '      }',
  '    }',
  '    if (-not $hasReparse) {',
  '      Remove-Item -LiteralPath $rt -Recurse -Force',
  '      if (Test-Path -LiteralPath $rt) { $pending = $true }',
  '    }',
  '  }',
  '  if (-not $pending) { break }',
  '  Start-Sleep -Milliseconds 250',
  '}',
  'if ($dd -and (Test-Path -LiteralPath $dd -PathType Container)) {',
  '  $di = $null',
  '  try { $di = Get-Item -LiteralPath $dd -Force -ErrorAction Stop } catch { $di = $null }',
  '  if ($null -ne $di -and -not ($di.Attributes -band [IO.FileAttributes]::ReparsePoint)) {',
  '    if (@(Get-ChildItem -LiteralPath $dd -Force).Count -eq 0) {',
  '      Remove-Item -LiteralPath $dd -Force',
  '    }',
  '  }',
  '}',
].join('\n');

const WIN32_DELAYED_CLEANUP_ENCODED = Buffer.from(
  WIN32_DELAYED_CLEANUP_SCRIPT,
  'utf16le',
).toString('base64');

const WIN32_RESERVED_DATA_ROOT_RE =
  /^[a-z]:(?:$|\/(?:windows|program files(?: \(x86\))?|programdata)(?:\/|$)|\/users(?:\/[^/]+)?$)/;
const WIN32_RESERVED_BIN_DIR_RE =
  /^[a-z]:(?:$|\/(?:windows|program files(?: \(x86\))?|programdata)(?:\/|$)|\/users$)/;
const WIN32_DRIVE_ABS_RE = /^[A-Za-z]:[/\\]/;
const WIN32_EXTENDED_OR_UNC_RE = /^(?:\\\\[?.]\\|\\\\|\/\/)/;

function canonicalWinPath(p: string): string {
  try {
    const resolved = (realpathSync.native ?? realpathSync)(p);
    const stripped = stripWinExtendedPrefix(resolved);
    return normalizeSlashes(stripped)
      .replace(/\/+/g, '/')
      .replace(/\/+$/, '')
      .toLowerCase();
  } catch {
    return normalizeSlashes(p)
      .replace(/\/+/g, '/')
      .replace(/\/+$/, '')
      .toLowerCase();
  }
}

function hasUnsafeWin32PathForm(raw: string): boolean {
  if (raw.trim() === '' || /[\0\r\n]/.test(raw)) return true;
  if (WIN32_EXTENDED_OR_UNC_RE.test(raw)) return true;
  if (!WIN32_DRIVE_ABS_RE.test(raw)) return true;
  const slashNorm = normalizeSlashes(raw);
  if (/\/{2,}/.test(slashNorm)) return true;
  const segs = slashNorm.replace(/\/+$/, '').split('/');
  if (segs.includes('..') || segs.includes('.')) return true;
  if (segs.slice(1).some((seg) => /[.\s]+$/.test(seg))) return true;
  // 拒绝根目录下首层 8.3 短名 (含带扩展名短名如 C:\PROGRA~1、C:\PROGRA~1.EXT) 绕过保留系统目录黑名单
  const firstSeg = segs[1] ?? '';
  if (/~\d+(?:\.[^/\\]+)?$/.test(firstSeg)) return true;
  return false;
}

/** 校验待延迟清理的 dataDir 根路径严格为常规非保留目录 */
export function isSafeScheduledDataDir(dataDir: string): boolean {
  if (hasUnsafeWin32PathForm(dataDir)) return false;
  const normDd = normalizeSlashes(dataDir).replace(/\/+$/, '').toLowerCase();
  if (
    normDd === '' ||
    normDd === '/' ||
    WIN32_RESERVED_DATA_ROOT_RE.test(normDd)
  ) {
    return false;
  }
  const canonDd = canonicalWinPath(dataDir);
  if (
    canonDd === '' ||
    canonDd === '/' ||
    WIN32_RESERVED_DATA_ROOT_RE.test(canonDd)
  ) {
    return false;
  }
  return true;
}

/** 校验待延迟清理私有运行时路径严格位于安全 `<dataDir>/runtime` 下 (兼容自定义 `-DataDir` / `CLIS_INSTALL_HOME`, 拒绝系统根与 `..` 穿越) */
export function isSafeScheduledRuntimeDir(
  runtimeDir: string,
  dataDir: string,
): boolean {
  if (!isSafeScheduledDataDir(dataDir) || hasUnsafeWin32PathForm(runtimeDir)) {
    return false;
  }
  const normRt = normalizeSlashes(runtimeDir).replace(/\/+$/, '').toLowerCase();
  const normDd = normalizeSlashes(dataDir).replace(/\/+$/, '').toLowerCase();
  const canonRt = canonicalWinPath(runtimeDir);
  if (WIN32_RESERVED_DATA_ROOT_RE.test(canonRt)) return false;
  return (
    normRt !== normDd &&
    isWithinDir(runtimeDir, dataDir) &&
    normRt === `${normDd}/runtime`
  );
}

/** 校验待延迟清理 `.cmd` / `.bat` 入口路径为常规绝对盘符路径、非系统保留根且无穿越 */
export function isSafeScheduledBinPath(binPath: string): boolean {
  if (hasUnsafeWin32PathForm(binPath)) return false;
  const norm = normalizeSlashes(binPath).replace(/\/+$/, '').toLowerCase();
  const slash = norm.lastIndexOf('/');
  const parentDir = slash <= 0 ? norm : norm.slice(0, slash);
  if (
    WIN32_RESERVED_BIN_DIR_RE.test(norm) ||
    WIN32_RESERVED_BIN_DIR_RE.test(parentDir)
  ) {
    return false;
  }
  const canon = canonicalWinPath(binPath);
  const canonSlash = canon.lastIndexOf('/');
  const canonParent = canonSlash <= 0 ? canon : canon.slice(0, canonSlash);
  if (
    WIN32_RESERVED_BIN_DIR_RE.test(canon) ||
    WIN32_RESERVED_BIN_DIR_RE.test(canonParent)
  ) {
    return false;
  }
  return /\.(?:cmd|bat)$/i.test(norm);
}

/** 判断当前进程是否正由目标 Windows `.cmd` / `.bat` 包装入口拉起 (`install.ps1` 会设 `CLIS_ENTRY_ARGV1=%~f0`, 兼容 8.3 短路径) */
export function isRunningWindowsBatchShim(
  binPath: string,
  env: NodeJS.ProcessEnv,
  realpathFn?: (path: string) => string | null,
): boolean {
  if (!isSafeScheduledBinPath(binPath)) return false;
  const entryArgv1 = (env.CLIS_ENTRY_ARGV1 ?? '').trim();
  if (entryArgv1 === '') return false;
  if (
    normalizeSlashes(entryArgv1).toLowerCase() ===
    normalizeSlashes(binPath).toLowerCase()
  ) {
    return true;
  }
  const canon = (p: string): string => {
    if (realpathFn !== undefined) {
      const hit = realpathFn(p);
      return normalizeSlashes(hit ?? p).toLowerCase();
    }
    return canonicalWinPath(p);
  };
  return canon(entryArgv1) === canon(binPath);
}

/**
 * 经 `cmd.exe /d /s /c "start \"\" /b ..."` 派生隐藏 PowerShell 子进程执行退出后延迟清理:
 * 相比直接 `spawn(powershell, { detached: true })`, 经 `start /b` 创建的进程在 Bun Windows 下
 * 不会被父进程 Job Object 随退出一并终止, 且同步等待 `cmd.exe` 返回即可真实确认调度成败。
 */
export function scheduleWindowsDelayedRuntimeCleanup(
  input: DelayedRuntimeCleanupInput,
): boolean {
  const safeDataDir = isSafeScheduledDataDir(input.dataDir)
    ? input.dataDir
    : '';
  let safeRuntimeDir = '';
  if (input.runtimeDir !== undefined && input.runtimeDir !== '') {
    if (!isSafeScheduledRuntimeDir(input.runtimeDir, input.dataDir)) {
      return false;
    }
    safeRuntimeDir = input.runtimeDir;
  }
  let safeBinPath = '';
  if (input.binPath !== undefined && input.binPath !== '') {
    if (!isSafeScheduledBinPath(input.binPath)) return false;
    safeBinPath = input.binPath;
  }
  if (safeRuntimeDir === '' && safeBinPath === '') return false;

  let safeBinDir = '';
  if (
    safeBinPath !== '' &&
    safeDataDir !== '' &&
    input.binDir !== undefined &&
    !hasUnsafeWin32PathForm(input.binDir) &&
    isWithinDir(input.binDir, safeDataDir) &&
    normalizeSlashes(input.binDir).replace(/\/+$/, '').toLowerCase() !==
      normalizeSlashes(safeDataDir).replace(/\/+$/, '').toLowerCase()
  ) {
    safeBinDir = input.binDir;
  }

  const hasUnsafeCmdPath = (p: string): boolean =>
    /[\r\n\0"]/.test(p) || p.split(/[/\\]/).includes('..');
  const WIN32_CMD_EXE_RE = /^[A-Za-z]:[/\\].*[/\\]cmd\.exe$/i;
  const sysRootCandidates = [
    input.env.SystemRoot,
    input.env.SYSTEMROOT,
    input.env.WINDIR,
    input.env.windir,
  ];
  let sysRoot = 'C:\\Windows';
  for (const raw of sysRootCandidates) {
    const trimmed = raw?.trim() ?? '';
    if (WIN32_DRIVE_ABS_RE.test(trimmed) && !hasUnsafeCmdPath(trimmed)) {
      sysRoot = trimmed;
      break;
    }
  }
  const cmdCandidate = win32.join(sysRoot, 'System32', 'cmd.exe');
  const rawComspec =
    input.env.ComSpec?.trim() || input.env.COMSPEC?.trim() || '';
  let comspec = '';
  if (input.pathExists(cmdCandidate)) {
    comspec = cmdCandidate;
  } else if (
    WIN32_CMD_EXE_RE.test(rawComspec) &&
    !hasUnsafeCmdPath(rawComspec) &&
    input.pathExists(rawComspec)
  ) {
    comspec = rawComspec;
  }
  if (comspec === '') return false;

  const psCandidate = win32.join(
    sysRoot,
    'System32',
    'WindowsPowerShell',
    'v1.0',
    'powershell.exe',
  );
  if (!input.pathExists(psCandidate) || !SAFE_EXE_PATH_RE.test(psCandidate)) {
    return false;
  }
  const psBin = psCandidate;

  const cmdLine = `"start "" /b "${psBin}" -NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand ${WIN32_DELAYED_CLEANUP_ENCODED}"`;
  try {
    const res = spawnSync(comspec, ['/d', '/s', '/c', cmdLine], {
      stdio: 'ignore',
      windowsHide: true,
      windowsVerbatimArguments: true,
      timeout: 5_000,
      env: {
        ...input.env,
        CLIS_CLEANUP_PID: String(input.pid),
        CLIS_CLEANUP_BIN_PATH: safeBinPath,
        CLIS_CLEANUP_BIN_DIR: safeBinDir,
        CLIS_CLEANUP_RUNTIME_DIR: safeRuntimeDir,
        CLIS_CLEANUP_DATA_DIR: safeDataDir,
      },
    });
    return res.error === undefined && res.status === 0;
  } catch {
    return false;
  }
}
