/**
 * `@iyowei/doze` 纯输入校验原语 (零外部依赖, 严守前导 `-`、分段 `@` 与 shell 元字符拦截)。
 */
import { DozeError } from './errors.ts';
import { type DozeLocale, loc } from './locale.ts';
import type { DozeOsPreference } from './types.ts';

const TARGET_NAME_RE = /^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$/;
const SAFE_SSH_PART_RE = /^[a-zA-Z0-9._:-]+$/;
const UNSAFE_SHELL_RE = /[;&|$`<>\\()[\]{}!*?~'"\s]/;
const CTRL_RE = /\p{Cc}/u;

const VALID_OS_VALUES: ReadonlySet<string> = new Set([
  'auto',
  'windows',
  'linux',
  'macos',
]);

/** 校验配置目标别名 (字母数字开头, 允许 `. _ -`, 最长 64 位) */
export function validateTargetName(raw: string, locale?: DozeLocale): string {
  const trimmed = raw.trim();
  if (!TARGET_NAME_RE.test(trimmed)) {
    throw new DozeError(
      'INVALID_TARGET',
      loc(
        locale,
        `无效的目标名称: ${trimmed || '(空)'} (仅允许字母数字开头及 . _ - 字符, 最长 64 位)`,
        `Invalid target name: ${trimmed || '(empty)'} (alphanumeric start, allowed . _ -, max 64 chars)`,
      ),
    );
  }
  return trimmed;
}

/** 校验安全 SSH 目标标识 (`~/.ssh/config` Host 别名、`user@host` 或 IP; 拦截前导 `-`、`user@-host` 与畸形 `@`) */
export function validateSafeSshTarget(
  raw: string,
  locale?: DozeLocale,
): string {
  const trimmed = raw.trim();
  const reject = (): never => {
    throw new DozeError(
      'INVALID_SSH_TARGET',
      loc(
        locale,
        `非法的 SSH 目标标识: ${trimmed || '(空)'}`,
        `Invalid SSH target identifier: ${trimmed || '(empty)'}`,
      ),
    );
  };
  if (
    trimmed === '' ||
    trimmed.startsWith('-') ||
    trimmed.length > 255 ||
    CTRL_RE.test(trimmed) ||
    UNSAFE_SHELL_RE.test(trimmed)
  ) {
    reject();
  }
  const parts = trimmed.split('@');
  if (parts.length > 2) reject();
  for (const part of parts) {
    if (part === '' || part.startsWith('-') || !SAFE_SSH_PART_RE.test(part)) {
      reject();
    }
  }
  return trimmed;
}

/** 校验安全主机名或 IP 地址 (禁止前导 `-`、空白、控制字符与 shell 元字符) */
export function validateSafeHost(raw: string, locale?: DozeLocale): string {
  const trimmed = raw.trim();
  if (
    trimmed === '' ||
    trimmed.startsWith('-') ||
    trimmed.length > 253 ||
    CTRL_RE.test(trimmed) ||
    UNSAFE_SHELL_RE.test(trimmed)
  ) {
    throw new DozeError(
      'INVALID_HOST',
      loc(
        locale,
        `非法的主机地址: ${trimmed || '(空)'}`,
        `Invalid host address: ${trimmed || '(empty)'}`,
      ),
    );
  }
  return trimmed;
}

/** 校验 TCP 端口号 (`1..65535`) */
export function validatePort(
  raw: unknown,
  fallback = 22,
  locale?: DozeLocale,
): number {
  if (raw === undefined) return fallback;
  const num = typeof raw === 'number' ? raw : Number(String(raw).trim());
  if (!Number.isInteger(num) || num < 1 || num > 65535) {
    throw new DozeError(
      'INVALID_PORT',
      loc(
        locale,
        `无效的端口号: ${String(raw)} (期望 1-65535 整数)`,
        `Invalid TCP port: ${String(raw)} (expected integer 1-65535)`,
      ),
    );
  }
  return num;
}

/** 校验并规范化远端操作系统偏好 (`auto | windows | linux | macos`, 兼容 `win` / `win32` / `mac` / `darwin` / `osx`) */
export function validateOsPreference(
  raw: string,
  locale?: DozeLocale,
): DozeOsPreference {
  const lower = raw.trim().toLowerCase();
  if (lower === 'win' || lower === 'win32') return 'windows';
  if (lower === 'mac' || lower === 'darwin' || lower === 'osx') return 'macos';
  if (VALID_OS_VALUES.has(lower)) return lower as DozeOsPreference;
  throw new DozeError(
    'INVALID_OS',
    loc(
      locale,
      `不支持的目标系统: ${raw} (可选: auto | windows | linux | macos)`,
      `Unsupported target OS: ${raw} (expected: auto | windows | linux | macos)`,
    ),
  );
}

/** 校验远端延迟触发毫秒数 (`0..600_000`) */
export function validateDelayMs(raw: unknown, locale?: DozeLocale): number {
  if (typeof raw !== 'number' || !Number.isFinite(raw)) {
    throw new DozeError(
      'INVALID_DELAY',
      loc(
        locale,
        `无效的延迟毫秒数: ${String(raw)} (期望 0-600000 之间数字)`,
        `Invalid delay in ms: ${String(raw)} (expected 0-600000)`,
      ),
    );
  }
  const rounded = Math.round(raw);
  if (rounded < 0 || rounded > 600_000) {
    throw new DozeError(
      'INVALID_DELAY',
      loc(
        locale,
        `延迟时间超出允许范围: ${String(rounded)}ms (允许 0-600000ms)`,
        `Delay out of allowed range: ${String(rounded)}ms (allowed 0-600000ms)`,
      ),
    );
  }
  return rounded;
}
