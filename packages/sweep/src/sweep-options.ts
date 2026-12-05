/**
 * 编排器构造期同步校验与只读选项快照解析 (内部模块, 供 `sweep.ts` 的 `createSweeper` 使用)。
 * 下游依赖: `config.ts` (`DEFAULT_EXCLUDE` / `mergeNames`)、`guard.ts` (`PathStyle`)、`errors.ts`。
 * 职责与红线: 同步校验 `roots` (必填非空绝对路径)、`exclude` / `include`、`home`、`policy.releaseSuspects`,
 * 违规立即同步抛 `SweepError('INVALID_ARGUMENT', ..., { field })`; 合并缺省 (`presets` 与 `rules` 同省略时默认 `{ node: {} }`,
 * `exclude` 缺省注入 `DEFAULT_EXCLUDE`, `excludeExplicit` 缺省 `false` 与扫描原语层同源对齐) 后返回深冻结只读快照。
 */
import { validatePresets, validateRules } from './config-validate.ts';
import { DEFAULT_EXCLUDE, mergeNames } from './config.ts';
import { SweepError } from './errors.ts';
import { safeOsHomedir } from './guard-device.ts';
import { type PathStyle, isFilesystemRootBody, nativeStyle } from './guard.ts';
import { type SweepLocale, loc } from './locale.ts';
import type { PresetsMap } from './presets.ts';
import type { CustomRule } from './rules.ts';
import type { ResolvedSweepOptions, SweepOptions } from './types.ts';

const invalidArgument = (
  field: string,
  message: string,
  locale?: SweepLocale,
): SweepError =>
  new SweepError(
    'INVALID_ARGUMENT',
    loc(locale, `${message} (字段: ${field})`, `${message} (field: ${field})`),
    { field },
  );

function assertNameArray(
  value: unknown,
  field: string,
  required: boolean,
  locale?: SweepLocale,
): void {
  if (value === undefined) {
    if (required) {
      throw invalidArgument(
        field,
        loc(locale, '为必填项', 'is required'),
        locale,
      );
    }
    return;
  }
  if (
    !Array.isArray(value) ||
    value.some((item) => typeof item !== 'string' || item === '')
  ) {
    throw invalidArgument(
      field,
      loc(
        locale,
        '必须是非空字符串数组',
        'must be an array of non-empty strings',
      ),
      locale,
    );
  }
  if (required && value.length === 0) {
    throw invalidArgument(
      field,
      loc(locale, '不能为空数组', 'cannot be an empty array'),
      locale,
    );
  }
}

/** 匹配 win32 盘符绝对根 (`C:\` / `C:/`) 或 UNC 共享根 (`\\host\share`), 拦截盘符相对路径 (`C:foo`) 与设备前缀 (`\\?\` / `\\.\`) */
const WIN32_ABS_ROOT_RE =
  /^(?:[A-Za-z]:[/\\]|[/\\]{2}(?![?.][/\\])[^/\\]+[/\\][^/\\]+)/;

function isAbsoluteRoot(root: string, style: PathStyle): boolean {
  return style.name === 'win32'
    ? WIN32_ABS_ROOT_RE.test(root)
    : style.ops.isAbsolute(root);
}

/** 构造期同步校验 (同步抛 SweepError('INVALID_ARGUMENT')) */
export function assertSweepOptions(options: SweepOptions): void {
  if (typeof options !== 'object' || options === null) {
    throw invalidArgument('options', '构造选项必须是对象');
  }
  const locale = options.locale;
  assertNameArray(options.roots, 'roots', true, locale);
  const style = options.style ?? nativeStyle();
  if (options.roots.some((root) => !isAbsoluteRoot(root, style))) {
    throw invalidArgument(
      'roots',
      loc(locale, '必须是绝对路径', 'must contain absolute paths'),
      locale,
    );
  }
  if (options.roots.some((root) => isFilesystemRootBody(root, style))) {
    throw invalidArgument(
      'roots',
      loc(
        locale,
        '不能包含文件系统根目录',
        'cannot contain filesystem root directories',
      ),
      locale,
    );
  }
  assertNameArray(options.exclude, 'exclude', false, locale);
  assertNameArray(options.include, 'include', false, locale);
  if (
    options.home !== undefined &&
    options.home !== null &&
    (typeof options.home !== 'string' || options.home === '')
  ) {
    throw invalidArgument(
      'home',
      loc(
        locale,
        '必须是非空字符串或 null',
        'must be a non-empty string or null',
      ),
      locale,
    );
  }
  if (
    options.policy !== undefined &&
    (typeof options.policy !== 'object' ||
      options.policy === null ||
      typeof options.policy.releaseSuspects !== 'boolean')
  ) {
    throw invalidArgument(
      'policy',
      loc(
        locale,
        'releaseSuspects 必须是布尔值',
        'releaseSuspects must be a boolean',
      ),
      locale,
    );
  }
  const checkedPresets = validatePresets(options.presets, locale);
  if (!checkedPresets.ok) {
    throw invalidArgument(
      checkedPresets.failure.field,
      checkedPresets.failure.message,
      locale,
    );
  }
  const checkedRules = validateRules(options.rules, locale);
  if (!checkedRules.ok) {
    throw invalidArgument(
      checkedRules.failure.field,
      checkedRules.failure.message,
      locale,
    );
  }
}

/** 合并缺省并产出深冻结只读快照 */
export function resolveSweepOptions(
  options: SweepOptions,
): Readonly<ResolvedSweepOptions> {
  assertSweepOptions(options);
  const locale: SweepLocale = options.locale === 'en' ? 'en' : 'zh';
  const checkedPresets = validatePresets(options.presets, locale);
  const checkedRules = validateRules(options.rules, locale);
  let presets: PresetsMap;
  if (options.presets === undefined && options.rules === undefined) {
    presets = { node: {} };
  } else {
    presets = checkedPresets.ok ? checkedPresets.presets : {};
  }
  const rules: CustomRule[] = checkedRules.ok
    ? checkedRules.rules.map((r) => Object.freeze({ ...r }))
    : [];
  return Object.freeze({
    roots: Object.freeze([...options.roots]),
    exclude: Object.freeze(
      mergeNames(options.exclude ?? [...DEFAULT_EXCLUDE], []),
    ),
    // 白名单 include 绝不静默剔除 .git, 防止 include: ['.git'] 清空成 [] 后 fail-open 反转成全盘扫描
    include: Object.freeze([...new Set(options.include ?? [])]),
    presets: Object.freeze(presets),
    rules: Object.freeze(rules),
    excludeExplicit: options.excludeExplicit ?? false,
    home: options.home === undefined ? safeOsHomedir() || null : options.home,
    style: options.style ?? nativeStyle(),
    policy: Object.freeze({
      releaseSuspects: options.policy?.releaseSuspects ?? false,
    }),
    locale,
  });
}
