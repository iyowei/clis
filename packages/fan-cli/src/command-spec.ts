/**
 * `@iyowei/fan-cli` 命令面声明式单一事实来源 (Command Spec):
 * 统一定义全部子命令的路由分类、允许旗标集合、透传吃值旗标与位置参数形态,
 * 供 `args.ts`、`args-hints.ts` 与正交不变量测试共享, 从架构上杜绝子命令间漂移与边缘漏检。
 */
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';

export type FanSubcommand =
  | 'status'
  | 'set'
  | 'max'
  | 'min'
  | 'auto'
  | 'boost'
  | 'apply'
  | 'persist'
  | 'lang'
  | 'update'
  | 'uninstall';

export type NativeOptionFlag =
  | '--fan'
  | '--fixed'
  | '--once'
  | '--no-save'
  | '-w'
  | '--watch'
  | '--json'
  | '--lang'
  | '-h'
  | '--help'
  | '-V'
  | '--version';

export interface SubcommandSpec {
  readonly kind: 'native' | 'passthrough';
  readonly allowedFlags: ReadonlySet<NativeOptionFlag>;
  /** 仅 passthrough 子命令声明自身吃值旗标, 防止透传拆分吞掉其参数值 */
  readonly passthroughValueFlags?: ReadonlySet<string>;
  readonly requiresSpeed?: boolean;
  readonly acceptsBoostTemp?: boolean;
  readonly acceptsPersistAction?: boolean;
}

const GLOBAL_META_FLAGS: readonly NativeOptionFlag[] = [
  '--json',
  '--lang',
  '-h',
  '--help',
  '-V',
  '--version',
];

function flags(
  ...extra: readonly NativeOptionFlag[]
): ReadonlySet<NativeOptionFlag> {
  return new Set<NativeOptionFlag>([...extra, ...GLOBAL_META_FLAGS]);
}

export const SUBCOMMAND_SPECS: Readonly<Record<FanSubcommand, SubcommandSpec>> =
  {
    status: {
      kind: 'native',
      allowedFlags: flags('--fan', '-w', '--watch'),
    },
    set: {
      kind: 'native',
      allowedFlags: flags('--fan', '--fixed', '--once', '--no-save'),
      requiresSpeed: true,
    },
    max: {
      kind: 'native',
      allowedFlags: flags('--fan', '--once', '--no-save'),
    },
    min: {
      kind: 'native',
      allowedFlags: flags('--fan', '--fixed', '--once', '--no-save'),
    },
    auto: {
      kind: 'native',
      allowedFlags: flags('--fan', '--once', '--no-save'),
    },
    boost: {
      kind: 'native',
      allowedFlags: flags(),
      acceptsBoostTemp: true,
    },
    apply: {
      kind: 'native',
      allowedFlags: flags(),
    },
    persist: {
      kind: 'native',
      allowedFlags: flags(),
      acceptsPersistAction: true,
    },
    lang: {
      kind: 'passthrough',
      allowedFlags: flags(),
      passthroughValueFlags: new Set(['--lang']),
    },
    update: {
      kind: 'passthrough',
      allowedFlags: flags(),
      passthroughValueFlags: new Set(UPDATE_VALUE_FLAGS),
    },
    uninstall: {
      kind: 'passthrough',
      allowedFlags: flags(),
      passthroughValueFlags: new Set(UNINSTALL_VALUE_FLAGS),
    },
  };

export const ALL_SUBCOMMANDS = Object.keys(
  SUBCOMMAND_SPECS,
) as readonly FanSubcommand[];

export const NATIVE_SUBCOMMANDS: ReadonlySet<string> = new Set(
  ALL_SUBCOMMANDS.filter((cmd) => SUBCOMMAND_SPECS[cmd].kind === 'native'),
);

export function isPassthroughSubcommand(
  token: string | undefined,
): token is 'lang' | 'update' | 'uninstall' {
  return (
    token !== undefined &&
    token in SUBCOMMAND_SPECS &&
    SUBCOMMAND_SPECS[token as FanSubcommand].kind === 'passthrough'
  );
}
