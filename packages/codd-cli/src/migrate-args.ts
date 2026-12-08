/**
 * `codd migrate` 子命令参数解析与安全边界校验模块:
 * - 严禁 `--from-password` / `--to-password` 或 URI 内联明文密码进命令行;
 * - 完整保留 `--include` / `--exclude` 中的空格与特殊字符 (绝不按空白分词);
 * - 支持中英双语报错提示并统一抛出 `CliArgError` 或 `MigrateError`。
 */
import {
  type LangPreference,
  type Locale,
  parseLangPreference,
  t,
} from '@iyowei/cli-i18n';
import {
  MigrateError,
  type MigrateToolStrategy,
  parseMongoUri,
} from '@iyowei/codd';

import { CliArgError, MIGRATE_VALUE_FLAGS } from './args.ts';

export { MIGRATE_VALUE_FLAGS };

const FORBIDDEN_PASSWORD_FLAGS = new Set([
  '--from-password',
  '--to-password',
  '--password',
  '-p',
]);

export interface MigrateCliFlags {
  from?: string;
  fromArchive?: string;
  fromSsh?: string;
  fromUser?: string;
  fromAuthSource?: string;
  fromAuthMechanism?: string;
  to?: string;
  toSsh?: string;
  toUser?: string;
  toAuthSource?: string;
  toHost?: string;
  fromDb?: string;
  toDb?: string;
  maps: string[];
  includes: string[];
  excludes: string[];
  wizard: boolean;
  dryRun: boolean;
  stream: boolean;
  oplog: boolean;
  drop: boolean;
  stripDeprecatedIndexOptions: boolean;
  noIndexRestore: boolean;
  keepArchive: boolean;
  postBackup: boolean;
  tools: MigrateToolStrategy;
  toolsImage?: string;
  local: boolean;
  yes: boolean;
  json: boolean;
  help: boolean;
  lang?: LangPreference;
}

const isMongoUriLike = (val: string): boolean =>
  /^(?:mongodb(?:\+srv)?|docker|podman|ssh\+mongodb|mongodb\+ssh|k8s|kubectl|container):\/\//i.test(
    val.trim(),
  );

const takeRequiredValue = (
  argv: readonly string[],
  idx: number,
  flag: string,
  locale: Locale,
  allowSpacePreserve = false,
  allowSpacedLeadingDash = false,
): string => {
  const next = argv[idx + 1];
  const empty = allowSpacePreserve
    ? next === undefined || next.length === 0
    : next === undefined || next.trim() === '';
  const looksLikeFlag =
    !empty &&
    next!.startsWith('-') &&
    !(allowSpacedLeadingDash && /\s/.test(next!));
  if (empty || looksLikeFlag) {
    throw new CliArgError(
      t(
        locale,
        `参数 ${flag} 缺少取值, 请运行 codd migrate --help 查看说明`,
        `Option ${flag} requires a value; run 'codd migrate --help' for details`,
      ),
    );
  }
  return next!;
};

const takeInlineValue = (
  raw: string,
  flag: string,
  locale: Locale,
  allowSpacePreserve = false,
): string => {
  const val = raw.slice(flag.length + 1);
  if (allowSpacePreserve ? val.length === 0 : val.trim() === '') {
    throw new CliArgError(
      t(locale, `参数 ${flag} 缺少取值`, `Option ${flag} requires a value`),
    );
  }
  return val;
};

const checkNoCliInlinePassword = (
  flag: '--from' | '--to',
  rawValue: string,
  locale: Locale,
): void => {
  if (!isMongoUriLike(rawValue)) return;
  const parsed = parseMongoUri(rawValue, locale);
  if (parsed.hasInlinePassword) {
    const envVar =
      flag === '--from' ? 'CODD_FROM_PASSWORD' : 'CODD_TO_PASSWORD';
    throw new MigrateError(
      'INSECURE_URI',
      t(
        locale,
        `禁止在命令行 ${flag} URI 中明文传入密码 (${parsed.redacted}); 请改用环境变量 ${envVar} 或交互无回显输入`,
        `Plaintext passwords in ${flag} URI are forbidden (${parsed.redacted}); supply via ${envVar} or interactive no-echo prompt`,
      ),
    );
  }
};

const parseToolStrategy = (
  raw: string,
  locale: Locale,
): MigrateToolStrategy => {
  if (raw === 'auto' || raw === 'local' || raw === 'container') return raw;
  throw new CliArgError(
    t(
      locale,
      `参数 --tools 不支持 "${raw}" (可选值: auto | local | container)`,
      `Invalid --tools value "${raw}" (expected: auto | local | container)`,
    ),
  );
};

const parseLangOpt = (raw: string, locale: Locale): LangPreference => {
  const parsed = parseLangPreference(raw);
  if (parsed === null) {
    throw new CliArgError(
      t(
        locale,
        `参数 --lang 不支持 "${raw}" (可选值: system | en | zh)`,
        `Invalid --lang value "${raw}" (expected: system | en | zh)`,
      ),
    );
  }
  return parsed;
};

const assignValueFlag = (
  flags: MigrateCliFlags,
  key: string,
  val: string,
  locale: Locale,
): void => {
  switch (key) {
    case '--from':
      checkNoCliInlinePassword('--from', val, locale);
      flags.from = val;
      return;
    case '--from-archive':
      flags.fromArchive = val;
      return;
    case '--from-ssh':
      flags.fromSsh = val;
      return;
    case '--from-user':
      flags.fromUser = val;
      return;
    case '--from-auth-source':
      flags.fromAuthSource = val;
      return;
    case '--from-auth-mechanism':
      flags.fromAuthMechanism = val;
      return;
    case '--to':
      checkNoCliInlinePassword('--to', val, locale);
      flags.to = val;
      return;
    case '--to-ssh':
      flags.toSsh = val;
      return;
    case '--to-user':
      flags.toUser = val;
      return;
    case '--to-auth-source':
      flags.toAuthSource = val;
      return;
    case '--to-host':
      flags.toHost = val;
      return;
    case '--from-db':
      flags.fromDb = val;
      return;
    case '--to-db':
      flags.toDb = val;
      return;
    case '--map':
      flags.maps.push(val);
      return;
    case '--include':
      flags.includes.push(val);
      return;
    case '--exclude':
      flags.excludes.push(val);
      return;
    case '--tools':
      flags.tools = parseToolStrategy(val, locale);
      return;
    case '--tools-image':
      flags.toolsImage = val;
      return;
    case '--lang':
      flags.lang = parseLangOpt(val, locale);
      return;
    default:
      throw new CliArgError(
        t(
          locale,
          `codd migrate 未知选项「${key}」, 请运行 codd migrate --help 查看说明`,
          `Unknown option '${key}' for 'codd migrate'; run 'codd migrate --help' for usage`,
        ),
      );
  }
};

const VALUE_FLAG_SET = new Set(MIGRATE_VALUE_FLAGS);
const SPACE_PRESERVE_FLAGS = new Set(['--include', '--exclude']);
const SSH_VALUE_FLAGS = new Set(['--from-ssh', '--to-ssh']);

const validateMigrateFlagCombos = (
  flags: MigrateCliFlags,
  locale: Locale,
): void => {
  if (flags.help) return;

  if (flags.wizard && flags.json) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      t(
        locale,
        '--json 模式不支持交互向导 (-i / --wizard), 请改用显式命令行参数',
        'Interactive wizard (-i / --wizard) is disabled under --json; pass explicit CLI flags instead',
      ),
    );
  }
  if (flags.from !== undefined && flags.fromArchive !== undefined) {
    throw new CliArgError(
      t(
        locale,
        '--from 与 --from-archive 互斥, 请仅指定一种迁移源',
        '--from and --from-archive are mutually exclusive; specify only one source',
      ),
    );
  }
  if (
    flags.fromArchive !== undefined &&
    (flags.fromSsh !== undefined ||
      flags.fromUser !== undefined ||
      flags.fromAuthSource !== undefined ||
      flags.fromAuthMechanism !== undefined)
  ) {
    throw new CliArgError(
      t(
        locale,
        '--from-archive 离线归档模式不可与 --from-ssh / --from-user / --from-auth-* 同时使用',
        '--from-archive cannot be combined with --from-ssh, --from-user, or --from-auth-*',
      ),
    );
  }
  if (flags.fromArchive !== undefined && (flags.stream || flags.oplog)) {
    throw new CliArgError(
      t(
        locale,
        '--from-archive 离线归档模式不支持 --stream 或 --oplog',
        '--from-archive cannot be combined with --stream or --oplog',
      ),
    );
  }
  if (
    flags.maps.length > 0 &&
    (flags.fromDb !== undefined || flags.toDb !== undefined)
  ) {
    throw new CliArgError(
      t(
        locale,
        '--map 与 --from-db / --to-db 互斥, 请二选一',
        '--map cannot be combined with --from-db or --to-db',
      ),
    );
  }
};

/** 解析 `codd migrate` 子命令参数 */
export const parseMigrateArgs = (
  argv: readonly string[],
  locale: Locale = 'zh',
  inheritedJson = false,
): MigrateCliFlags => {
  const flags: MigrateCliFlags = {
    maps: [],
    includes: [],
    excludes: [],
    wizard: false,
    dryRun: false,
    stream: false,
    oplog: false,
    drop: false,
    stripDeprecatedIndexOptions: false,
    noIndexRestore: false,
    keepArchive: false,
    postBackup: false,
    tools: 'auto',
    local: false,
    yes: false,
    json: inheritedJson,
    help: false,
  };

  let i = 0;
  while (i < argv.length) {
    const arg = argv[i]!;
    const eqIdx = arg.indexOf('=');
    const flagName = eqIdx === -1 ? arg : arg.slice(0, eqIdx);

    if (FORBIDDEN_PASSWORD_FLAGS.has(flagName)) {
      throw new MigrateError(
        'INSECURE_URI',
        t(
          locale,
          `禁止通过命令行参数 (${flagName}) 传入数据库密码 (会泄露于 Shell 历史与 ps aux); 请使用环境变量 CODD_FROM_PASSWORD / CODD_TO_PASSWORD 或交互无回显输入`,
          `Passing database passwords via CLI flag (${flagName}) is forbidden (leaks to shell history and ps aux); use CODD_FROM_PASSWORD / CODD_TO_PASSWORD or interactive no-echo prompt`,
        ),
      );
    }

    if (arg === '-h' || arg === '--help') {
      flags.help = true;
    } else if (arg === '-i' || arg === '--wizard') {
      flags.wizard = true;
    } else if (arg === '--dry-run') {
      flags.dryRun = true;
    } else if (arg === '--stream') {
      flags.stream = true;
    } else if (arg === '--oplog') {
      flags.oplog = true;
    } else if (arg === '--drop') {
      flags.drop = true;
    } else if (arg === '--strip-deprecated-index-options') {
      flags.stripDeprecatedIndexOptions = true;
    } else if (arg === '--no-index-restore') {
      flags.noIndexRestore = true;
    } else if (arg === '--keep-archive') {
      flags.keepArchive = true;
    } else if (arg === '--post-backup') {
      flags.postBackup = true;
    } else if (arg === '--local') {
      flags.local = true;
    } else if (arg === '-y' || arg === '--yes') {
      flags.yes = true;
    } else if (arg === '--json') {
      flags.json = true;
    } else if (VALUE_FLAG_SET.has(flagName)) {
      const preserveSpaces = SPACE_PRESERVE_FLAGS.has(flagName);
      if (eqIdx !== -1) {
        assignValueFlag(
          flags,
          flagName,
          takeInlineValue(arg, flagName, locale, preserveSpaces),
          locale,
        );
      } else {
        assignValueFlag(
          flags,
          flagName,
          takeRequiredValue(
            argv,
            i,
            flagName,
            locale,
            preserveSpaces,
            SSH_VALUE_FLAGS.has(flagName),
          ),
          locale,
        );
        i += 1;
      }
    } else {
      throw new CliArgError(
        t(
          locale,
          `codd migrate 不支持的参数「${arg}」, 请运行 codd migrate --help 查看说明`,
          `Unknown argument '${arg}' for 'codd migrate'; run 'codd migrate --help' for usage`,
        ),
      );
    }
    i += 1;
  }

  validateMigrateFlagCombos(flags, locale);
  return flags;
};
