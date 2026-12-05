/**
 * `@iyowei/fan-cli` 轻量级子命令 (`status` / `min` / `max` / `auto` / `boost` / `apply`) 专项帮助定义。
 */
import type { FanSubcommand } from './args.ts';
import { CATALOG_EN, CATALOG_ZH, type HelpCatalog } from './help-catalog.ts';

function simpleCatalog(input: {
  zh: boolean;
  subtitle: string;
  summary: string;
  usage: readonly [string, string];
  options: HelpCatalog['options'];
  examples: HelpCatalog['examples'];
  envNotes: HelpCatalog['envNotes'];
}): HelpCatalog {
  const base = input.zh ? CATALOG_ZH : CATALOG_EN;
  return {
    subtitle: input.subtitle,
    summary: input.summary,
    usageArgs: input.usage,
    sections: {
      ...base.sections,
      notes: input.zh ? '说明' : 'Notes',
    },
    subcommands: [],
    options: input.options,
    metaOptions: [
      { flag: '-h, --help', desc: input.zh ? '显示本帮助' : 'Show this help' },
    ],
    examples: input.examples,
    envNotes: input.envNotes,
    exitCodes: base.exitCodes,
  };
}

function buildStatusCatalog(zh: boolean): HelpCatalog {
  return simpleCatalog({
    zh,
    subtitle: zh
      ? '查看风扇转速、核心温度与预设'
      : 'Inspect Fan Speeds & SoC Temp',
    summary: zh
      ? '只读查询当前实际/目标转速、允许区间、芯片温度与持久化状态。'
      : 'Read-only view of live RPMs, allowed limits, SoC temp, and preset.',
    usage: [
      zh ? 'status [选项]' : 'status [options]',
      'status --watch [0.1..3600s]',
    ],
    options: [
      {
        flag: '--fan',
        arg: '<index>',
        desc: zh ? '仅查看指定风扇' : 'Filter by fan index',
      },
      {
        flag: '-w, --watch',
        arg: '[sec]',
        desc: zh
          ? '原地刷新 (0.1–3600s, 默认 1s; 非 TTY 单行)'
          : 'Refresh in place (0.1–3600s, 1s; pipe: 1-line)',
      },
      {
        flag: '--json',
        desc: zh
          ? '单次 JSON 或 -w 逐行 NDJSON'
          : 'JSON output (NDJSON with -w)',
      },
      {
        flag: '--lang',
        arg: '<lang>',
        desc: zh ? '覆盖语言 (system | en | zh)' : 'Override language',
      },
    ],
    examples: [
      {
        cmd: 'fan status',
        desc: zh ? '单次查看全部风扇' : 'Show all fans once',
      },
      {
        cmd: 'fan status',
        tail: [
          ['flag', '-w'],
          ['arg', '1s'],
        ],
        desc: zh ? '每秒原地刷新状态面板' : 'Refresh live panel every 1s',
      },
      {
        cmd: 'fan status',
        tail: [['flag', '--json']],
        desc: zh ? '输出结构化 JSON' : 'Emit JSON snapshot',
      },
    ],
    envNotes: [
      {
        label: zh ? '权限' : 'Sudo',
        desc: zh ? '只读查询无需 sudo 提权' : 'Read-only, no sudo needed',
      },
    ],
  });
}

function buildMinCatalog(zh: boolean): HelpCatalog {
  return simpleCatalog({
    zh,
    subtitle: zh ? '设为硬件最低起转转速' : 'Set Minimum Spinning Speed',
    summary: zh
      ? '设为最低允许 RPM (不会停转); 默认作保底下限, 加 --fixed 锁定。'
      : 'Sets hardware min RPM (keeps spinning); thermal floor by default.',
    usage: [zh ? 'min [选项]' : 'min [options]', 'min --fan <index> [--fixed]'],
    options: [
      {
        flag: '--fan',
        arg: '<index>',
        desc: zh ? '仅作用于指定风扇' : 'Target single fan index',
      },
      {
        flag: '--fixed',
        desc: zh ? '锁定最低转速, 禁用升温提速' : 'Lock constant min RPM',
      },
      {
        flag: '--once, --no-save',
        desc: zh ? '仅本次固定生效, 不写 preset' : 'Apply once without saving',
      },
      { flag: '--json', desc: zh ? '以 JSON 格式输出' : 'Emit JSON result' },
      {
        flag: '--lang',
        arg: '<lang>',
        desc: zh ? '覆盖语言 (system | en | zh)' : 'Override language',
      },
    ],
    examples: [
      {
        cmd: 'fan min',
        desc: zh ? '设为最低保底下限并记住' : 'Set min floor and save',
      },
      {
        cmd: 'fan auto',
        desc: zh ? '停转请使用 auto 交还系统' : 'Use fan auto to spin down',
      },
    ],
    envNotes: [
      {
        label: zh ? '与 auto' : 'vs Auto',
        desc: zh
          ? 'min 会保持最低转; auto 可停转至 0 RPM'
          : 'min stays spinning; auto allows 0 RPM',
      },
    ],
  });
}

function buildMaxCatalog(zh: boolean): HelpCatalog {
  return simpleCatalog({
    zh,
    subtitle: zh ? '开启风扇最高全速模式' : 'Enable Full Fan Speed',
    summary: zh
      ? '将受控风扇拉满至各自 maxRpm 并默认记住, 传 --once 可临时生效。'
      : 'Drives fans to hardware maxRpm and saves preset unless --once.',
    usage: [zh ? 'max [选项]' : 'max [options]', 'max --fan <index> [--once]'],
    options: [
      {
        flag: '--fan',
        arg: '<index>',
        desc: zh ? '仅作用于指定风扇' : 'Target single fan index',
      },
      {
        flag: '--once, --no-save',
        desc: zh ? '仅本次全速, 不改预设' : 'Temporary max without save',
      },
      { flag: '--json', desc: zh ? '以 JSON 格式输出' : 'Emit JSON result' },
      {
        flag: '--lang',
        arg: '<lang>',
        desc: zh ? '覆盖语言 (system | en | zh)' : 'Override language',
      },
    ],
    examples: [
      {
        cmd: 'fan max',
        desc: zh ? '全速运行并持久化保存' : 'Full speed and persist',
      },
      {
        cmd: 'fan max',
        tail: [['flag', '--once']],
        desc: zh ? '临时全速散热不改预设' : 'Temporary burst only',
      },
    ],
    envNotes: [
      {
        label: zh ? '守护' : 'Daemon',
        desc: zh
          ? '持久化后合盖/睡眠仍会自动停转'
          : 'Auto releases on lid/sleep',
      },
    ],
  });
}

function buildAutoCatalog(zh: boolean): HelpCatalog {
  return simpleCatalog({
    zh,
    subtitle: zh ? '自动温控 (含积极散热)' : 'Automatic Thermal Control',
    summary: zh
      ? '低负载交还 macOS 停转至 0 RPM, 核心超阈值 (默认 45°C) 自动提速。'
      : 'Allows 0 RPM idle; daemon actively ramps above threshold (default 45°C).',
    usage: [
      zh ? 'auto [选项]' : 'auto [options]',
      'auto --fan <index> [--once]',
    ],
    options: [
      {
        flag: '--fan',
        arg: '<index>',
        desc: zh ? '仅恢复指定风扇' : 'Target single fan index',
      },
      {
        flag: '--once, --no-save',
        desc: zh ? '仅本次交还原生 auto (不提速)' : 'Temporary stock auto only',
      },
      { flag: '--json', desc: zh ? '以 JSON 格式输出' : 'Emit JSON result' },
      {
        flag: '--lang',
        arg: '<lang>',
        desc: zh ? '覆盖语言 (system | en | zh)' : 'Override language',
      },
    ],
    examples: [
      {
        cmd: 'fan auto',
        desc: zh
          ? '开启自动温控 (默认 > 45°C 提速)'
          : 'Save auto (> 45°C boost)',
      },
      {
        cmd: 'fan auto',
        tail: [['flag', '--once']],
        desc: zh ? '临时放手系统原生温控' : 'Temporary stock macOS auto',
      },
    ],
    envNotes: [
      {
        label: zh ? '自定义阈值' : 'Threshold',
        desc: zh
          ? '用 fan boost <30-85> 改起点; 降到阈值 - 3°C 释放回自动'
          : 'Use fan boost <30-85> to tune; releases 3°C below it',
      },
      {
        label: zh ? '停用守护' : 'Remove',
        desc: zh
          ? 'fan persist uninstall (留配置) / fan uninstall (全卸)'
          : 'fan persist uninstall (keep state) / fan uninstall',
      },
    ],
  });
}

function buildBoostCatalog(zh: boolean): HelpCatalog {
  return simpleCatalog({
    zh,
    subtitle: zh ? '查看或修改积极散热阈值' : 'Thermal Boost Threshold',
    summary: zh
      ? '调 auto/保底起速温度 (默认 45°C, 支持 30-85°C / 0.1°C / default / reset)。'
      : 'Set auto & floor boost temp (default 45°C, 30-85°C, 0.1°C, default/reset).',
    usage: [
      zh ? 'boost [温度|default] [选项]' : 'boost [temp|default] [options]',
      'boost 55',
    ],
    options: [
      { flag: '--json', desc: zh ? '以 JSON 格式输出' : 'Emit JSON result' },
      {
        flag: '--lang',
        arg: '<lang>',
        desc: zh ? '覆盖语言 (system | en | zh)' : 'Override language',
      },
    ],
    examples: [
      {
        cmd: 'fan boost',
        desc: zh
          ? '只读查看当前阈值与曲线 (无需 sudo)'
          : 'Inspect threshold (no sudo)',
      },
      {
        cmd: 'fan boost',
        tail: [['arg', '55']],
        desc: zh
          ? '将起速阈值改为 55°C (也支持 55.5°C / 55c)'
          : 'Set threshold to 55°C (also 55.5°C / 55c)',
      },
      {
        cmd: 'fan boost',
        tail: [['arg', 'default']],
        desc: zh
          ? '恢复系统默认阈值 45°C (别名 reset)'
          : 'Reset threshold to 45°C (alias: reset)',
      },
    ],
    envNotes: [
      {
        label: zh ? '共享存储' : 'Storage',
        desc: zh
          ? '写入 state.json boostTempC, 与后台守护实时同步'
          : 'Saved in state.json boostTempC, synced live with daemon',
      },
      {
        label: zh ? '作用范围' : 'Scope',
        desc: zh
          ? '同时作用于 auto 与保底下限 (--fixed / --once 除外)'
          : 'Applies to auto & floor (--fixed / --once unaffected)',
      },
    ],
  });
}

function buildApplyCatalog(zh: boolean): HelpCatalog {
  return simpleCatalog({
    zh,
    subtitle: zh ? '立即重新应用已存预设' : 'Re-apply Saved Preset',
    summary: zh
      ? '读取 state.json 内保存的转速配置并立即下发到全部风扇。'
      : 'Reads state.json and applies saved targets across all fans.',
    usage: [zh ? 'apply [选项]' : 'apply [options]', 'apply --json'],
    options: [
      { flag: '--json', desc: zh ? '以 JSON 格式输出' : 'Emit JSON result' },
      {
        flag: '--lang',
        arg: '<lang>',
        desc: zh ? '覆盖语言 (system | en | zh)' : 'Override language',
      },
    ],
    examples: [
      {
        cmd: 'fan apply',
        desc: zh ? '按 state.json 恢复全部风扇' : 'Apply saved state.json',
      },
    ],
    envNotes: [
      {
        label: zh ? '空预设' : 'Empty',
        desc: zh ? '若尚无预设则提示并保持现状' : 'No-op when no preset exists',
      },
    ],
  });
}

const SIMPLE_CATALOG_BUILDERS: Partial<
  Record<
    FanSubcommand,
    { badgeLabel: string; build: (zh: boolean) => HelpCatalog }
  >
> = {
  status: { badgeLabel: 'FAN STATUS', build: buildStatusCatalog },
  min: { badgeLabel: 'FAN MIN', build: buildMinCatalog },
  max: { badgeLabel: 'FAN MAX', build: buildMaxCatalog },
  auto: { badgeLabel: 'FAN AUTO', build: buildAutoCatalog },
  boost: { badgeLabel: 'FAN BOOST', build: buildBoostCatalog },
  apply: { badgeLabel: 'FAN APPLY', build: buildApplyCatalog },
};

export function resolveSimpleSubcommandCatalog(
  subcommand: FanSubcommand | undefined,
  zh: boolean,
): { cat: HelpCatalog; badgeLabel: string } | undefined {
  if (subcommand === undefined) return undefined;
  const entry = SIMPLE_CATALOG_BUILDERS[subcommand];
  if (entry === undefined) return undefined;
  return { badgeLabel: entry.badgeLabel, cat: entry.build(zh) };
}
