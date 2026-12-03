/**
 * 清单校验共用底层原语 (内部模块, 供 `validate.ts` 与 `validate-sections.ts` 共用, 不进入公开 `.d.ts` 发行面)。
 * 所有配置错误均原生按 `locale` 输出中英文, 消除 CLI 侧正则回译并避免两校验模块重复实现。
 */
import { type CoddLocale, loc } from './locale.ts';
import { ConfigError } from './types.ts';

export const isPlainObject = (val: unknown): val is Record<string, unknown> =>
  val !== null && typeof val === 'object' && !Array.isArray(val);

export const hasPathTraversal = (p: string): boolean =>
  p.split('/').includes('..');

export const checkAllowedKeys = (
  obj: Record<string, unknown>,
  allowed: Set<string>,
  scope: string,
  locale?: CoddLocale,
): void => {
  for (const key of Object.keys(obj)) {
    if (!allowed.has(key)) {
      throw new ConfigError(
        loc(
          locale,
          `${scope} 包含不支持的字段: '${key}'`,
          `${scope} contains unsupported field '${key}'`,
        ),
      );
    }
  }
};

export const isValidAlnum = (val: unknown, re: RegExp): val is string =>
  typeof val === 'string' &&
  val.length > 0 &&
  re.test(val) &&
  val !== 'CHANGE_ME';

export const checkAlnum = (
  val: unknown,
  label: string,
  re: RegExp,
  locale?: CoddLocale,
): string => {
  if (!isValidAlnum(val, re)) {
    throw new ConfigError(
      loc(
        locale,
        `${label} 必须为非空字母数字字符串, 且不能为 CHANGE_ME`,
        `${label} must be a non-empty alphanumeric string and not CHANGE_ME`,
      ),
    );
  }
  return val;
};

export const checkIntRange = (
  val: unknown,
  min: number,
  max: number,
  label: string,
  locale?: CoddLocale,
): number => {
  if (
    typeof val !== 'number' ||
    !Number.isInteger(val) ||
    val < min ||
    val > max
  ) {
    throw new ConfigError(
      loc(
        locale,
        `${label} 必须为 ${min}-${max} 之间的整数, 当前为 ${String(val)}`,
        `${label} must be an integer between ${min} and ${max} (got ${String(val)})`,
      ),
    );
  }
  return val;
};

export const checkFiniteRange = (
  val: unknown,
  min: number,
  max: number,
  label: string,
  locale?: CoddLocale,
): void => {
  if (
    typeof val !== 'number' ||
    !Number.isFinite(val) ||
    val < min ||
    val > max
  ) {
    throw new ConfigError(
      loc(
        locale,
        `${label} 必须为 ${min}-${max} 之间的有限数字, 当前为 ${String(val)}`,
        `${label} must be a finite number between ${min} and ${max} (got ${String(val)})`,
      ),
    );
  }
};

export const checkPattern = (
  val: unknown,
  re: RegExp,
  label: string,
  opts?: { forbidDotDot?: boolean; locale?: CoddLocale },
): string => {
  if (
    typeof val !== 'string' ||
    !re.test(val) ||
    (opts?.forbidDotDot && val.includes('..'))
  ) {
    throw new ConfigError(
      loc(
        opts?.locale,
        `${label} 格式非法或含不允许字符: '${String(val)}'`,
        `${label} has invalid format or disallowed characters: '${String(val)}'`,
      ),
    );
  }
  return val;
};

export const checkDnsLabel = (
  val: unknown,
  label: string,
  maxLen: number,
  re: RegExp,
  locale?: CoddLocale,
): string => {
  if (
    typeof val !== 'string' ||
    val.length === 0 ||
    val.length > maxLen ||
    !re.test(val)
  ) {
    throw new ConfigError(
      loc(
        locale,
        `${label} 须为合规 DNS-1123 标签 (仅小写字母、数字和中间连字符, <= ${maxLen} 字符), 当前为 '${String(val)}'`,
        `${label} must be a valid DNS-1123 label (lowercase alphanumeric and interior '-', <= ${maxLen} chars; got '${String(val)}')`,
      ),
    );
  }
  return val;
};

export const checkK8sResourceName = (
  val: unknown,
  label: string,
  re: RegExp,
  locale?: CoddLocale,
): void => {
  if (typeof val !== 'string') {
    throw new ConfigError(
      loc(locale, `${label} 必须为字符串`, `${label} must be a string`),
    );
  }
  if (val === '') return;
  if (val.length > 253 || !re.test(val)) {
    throw new ConfigError(
      loc(
        locale,
        `${label} 须为合规 Kubernetes 资源名 (小写字母、数字、点或连字符, <= 253 字符), 当前为 '${val}'`,
        `${label} must be a valid Kubernetes resource name (lowercase alphanumeric, '.', or '-', <= 253 chars; got '${val}')`,
      ),
    );
  }
};
