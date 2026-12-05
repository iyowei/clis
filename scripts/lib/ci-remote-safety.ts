/**
 * 跨主机真机 CI 预演路径安全校验与 Shell/PowerShell 转义原语 (供 ci-remote-core.ts 复用)。
 */

const UNSAFE_REMOTE_DIR_RE = /["&|<>%^!`$';()*?[\]\u2018-\u201E]/;
const WIN32_RESERVED_REMOTE_ROOT_RE =
  /^[a-z]:(?:$|\/(?:windows|program files(?: \(x86\))?|programdata)(?:\/|$)|\/users(?:\/[^/]+)?$|\/[^/]*~\d+(?:\.[^/]+)?(?:\/|$))/;
const POSIX_RESERVED_REMOTE_ROOTS = new Set([
  '/',
  '/usr',
  '/bin',
  '/sbin',
  '/etc',
  '/var',
  '/opt',
  '/tmp',
  '/private',
  '/private/etc',
  '/private/tmp',
  '/private/var',
  '/system',
  '/library',
  '/applications',
  '/users',
  '/home',
  '/root',
]);

function hasControlChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return true;
  }
  return false;
}

function isReservedRemoteRoot(normLower: string): boolean {
  if (/^[a-z]:/.test(normLower)) {
    return WIN32_RESERVED_REMOTE_ROOT_RE.test(normLower);
  }
  return (
    POSIX_RESERVED_REMOTE_ROOTS.has(normLower) ||
    normLower.startsWith('/system/') ||
    /^\/(?:users|home)\/[^/]+$/.test(normLower)
  );
}

/** 校验远端缓存目录路径安全 (按目标 OS 绑定路径风味, 拦截控制字符、系统保留根、UNC 与 NTFS 尾点/尾空格段) */
export function assertSafeRemoteDir(
  rawDir: string,
  targetOs?: 'windows' | 'posix',
): string {
  const trimmed = rawDir.trim();
  if (
    trimmed === '' ||
    trimmed.startsWith('-') ||
    trimmed.endsWith('\\') ||
    hasControlChar(trimmed) ||
    UNSAFE_REMOTE_DIR_RE.test(trimmed)
  ) {
    throw new Error(`--remote-dir 含非法 Shell 元字符或控制字符: ${rawDir}`);
  }
  const norm = trimmed.replaceAll('\\', '/').replace(/\/+$/, '');
  const isPosixAbs =
    norm.startsWith('/') && !norm.startsWith('//') && norm !== '/';
  const isWinAbs = /^[A-Za-z]:\/.+/.test(norm);
  let isAllowedAbs: boolean;
  if (targetOs === 'windows') {
    isAllowedAbs = isWinAbs;
  } else if (targetOs === 'posix') {
    isAllowedAbs = isPosixAbs;
  } else {
    isAllowedAbs = isPosixAbs || isWinAbs;
  }
  const segs = norm.split('/');
  const hasBadSeg = segs
    .slice(1)
    .some((s) => s === '' || s === '.' || s === '..' || /[.\s]+$/.test(s));
  if (!isAllowedAbs || hasBadSeg || isReservedRemoteRoot(norm.toLowerCase())) {
    throw new Error(
      `--remote-dir 必须为非保留根、非 UNC 绝对路径且不含 ./../尾点或尾空格段: ${rawDir}`,
    );
  }
  return trimmed;
}

/** 将 PowerShell 脚本编码为 UTF-16LE Base64 (供 pwsh -EncodedCommand 使用, 免疫 cmd.exe 引号转义) */
export function encodePowerShellCommand(script: string): string {
  return Buffer.from(script, 'utf16le').toString('base64');
}

/** 安全单引号转义 POSIX shell 片段 */
export function quotePosixArg(value: string): string {
  return `'${value.replaceAll("'", "'\\''")}'`;
}

/** 安全单引号转义 PowerShell 字符串字面量 (覆盖 ASCII 与 Unicode 弯单引号 U+2018-U+201B) */
export function quotePsLiteral(value: string): string {
  return `'${value.replace(/['\u2018-\u201B]/g, '$&$&')}'`;
}
