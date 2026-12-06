/**
 * `@iyowei/fan-cli` 子命令专项帮助目录 (全部行显示宽度受控在 <= 80 列以内)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';

import type { FanSubcommand } from './args.ts';
import { CATALOG_EN, CATALOG_ZH, type HelpCatalog } from './help-catalog.ts';
import { resolveSimpleSubcommandCatalog } from './help-subcommands-simple.ts';

const PERSIST_ZH: HelpCatalog = {
  subtitle: '持久化守护服务管理 (LaunchDaemon)',
  summary:
    '管理开机与睡眠/开盖自动恢复服务 (持久化 set/max/min/auto/boost 自动安装)。',
  usageArgs: ['persist [status|install|sync|uninstall]', 'persist [选项]'],
  sections: {
    usage: '用法',
    subcommands: '动作',
    options: '选项',
    examples: '示例',
    notes: '系统文件与彻底卸载',
    exitCodes: '退出码',
    docs: '文档与源码',
  },
  subcommands: [
    { name: 'status', desc: '查看守护状态与文件路径 (默认, 无需 sudo)' },
    { name: 'install', desc: '安装或修复原生守护并启动服务 (需 sudo)' },
    { name: 'sync', desc: '按需幂等同步原生守护 (未变更时零 sudo)' },
    { name: 'uninstall', desc: '卸载守护并切回 auto (state.json 预设保留)' },
  ],
  options: [
    { flag: '--json', desc: '以 JSON 格式输出守护状态' },
    {
      flag: '--lang',
      arg: '<lang>',
      desc: '单次覆盖显示语言 (system | en | zh)',
    },
  ],
  metaOptions: [{ flag: '-h, --help', desc: '显示 persist 专项帮助' }],
  examples: [
    { cmd: 'fan persist status', desc: '只读检查守护与当前预设' },
    { cmd: 'fan persist install', desc: '预先安装或重载守护服务' },
    {
      cmd: 'fan persist uninstall',
      desc: '停守护并切回 auto (留配置; 全卸用 fan uninstall)',
    },
  ],
  envNotes: [
    { label: '数据目录', desc: '/Library/Application Support/iyowei-fan' },
    { label: '核心文件', desc: 'state.json / fan-helper / fan.sock (IPC)' },
    { label: '系统服务', desc: '/Library/LaunchDaemons/com.iyowei.fan.plist' },
    { label: '运行日志', desc: '/var/log/iyowei-fan.log' },
  ],
  exitCodes: CATALOG_ZH.exitCodes,
};

const PERSIST_EN: HelpCatalog = {
  subtitle: 'Persistence Daemon (LaunchDaemon)',
  summary:
    'Manages boot/wake & thermal daemon (auto-installed on saved writes).',
  usageArgs: ['persist [status|install|sync|uninstall]', 'persist [options]'],
  sections: {
    usage: 'Usage',
    subcommands: 'Actions',
    options: 'Options',
    examples: 'Examples',
    notes: 'System Files & Removal',
    exitCodes: 'Exit Codes',
    docs: 'Docs & Source',
  },
  subcommands: [
    { name: 'status', desc: 'Show install/run status and paths (no sudo)' },
    { name: 'install', desc: 'Install/repair daemon and load service (sudo)' },
    { name: 'sync', desc: 'Idempotently sync daemon if changed (0 sudo ok)' },
    {
      name: 'uninstall',
      desc: 'Unload daemon & release fans (keeps state.json)',
    },
  ],
  options: [
    { flag: '--json', desc: 'Emit daemon status as JSON' },
    { flag: '--lang', arg: '<lang>', desc: 'Override display language' },
  ],
  metaOptions: [{ flag: '-h, --help', desc: 'Show persist command help' }],
  examples: [
    { cmd: 'fan persist status', desc: 'Inspect daemon and saved preset' },
    { cmd: 'fan persist install', desc: 'Pre-install or repair the daemon' },
    {
      cmd: 'fan persist uninstall',
      desc: 'Unload daemon & release fans (full: fan uninstall)',
    },
  ],
  envNotes: [
    { label: 'Data Dir', desc: '/Library/Application Support/iyowei-fan' },
    {
      label: 'Core Files',
      desc: 'state.json / fan-helper / fan.sock (local IPC)',
    },
    { label: 'Plist', desc: '/Library/LaunchDaemons/com.iyowei.fan.plist' },
    { label: 'Log', desc: '/var/log/iyowei-fan.log' },
  ],
  exitCodes: CATALOG_EN.exitCodes,
};

const SET_ZH: HelpCatalog = {
  subtitle: '设定手动风扇转速 (RPM 或百分比)',
  summary:
    '默认记住并作保底下限 (默认 45->63°C 较积极, fan boost 可调); --fixed 锁恒速。',
  usageArgs: [
    'set <rpm|percent> [选项]',
    'set --fan <index> <rpm|percent> [选项]',
  ],
  sections: {
    usage: '用法',
    subcommands: '转速格式',
    options: '选项',
    examples: '示例',
    notes: '限幅与停转区别',
    exitCodes: '退出码',
    docs: '文档与源码',
  },
  subcommands: [
    { name: '<rpm>', desc: '正数转数 (须在区间内; 仅多扇异限时单颗限幅)' },
    { name: '<percent>%', desc: '区间比例 (0% = 最低起转, 100% = 最高转速)' },
  ],
  options: [
    { flag: '--fan', arg: '<index>', desc: '仅控制指定编号风扇 (如 0 或 1)' },
    { flag: '--fixed', desc: '锁死恒速, 禁用超阈值高温提速 (忽略 fan boost)' },
    { flag: '--once, --no-save', desc: '仅本次固定转速生效, 不写 state.json' },
    { flag: '--json', desc: '以 JSON 格式输出结果' },
    { flag: '--lang', arg: '<lang>', desc: '单次覆盖语言 (system | en | zh)' },
  ],
  metaOptions: [{ flag: '-h, --help', desc: '显示 set 专项帮助' }],
  examples: [
    {
      cmd: 'fan set',
      tail: [['arg', '3000']],
      desc: '设 3000 RPM 保底下限并记住',
    },
    { cmd: 'fan set', tail: [['arg', '60%']], desc: '设 60% 保底下限并记住' },
    {
      cmd: 'fan set',
      tail: [
        ['arg', '3000'],
        ['flag', '--fixed'],
      ],
      desc: '锁定恒定 3000 RPM',
    },
    {
      cmd: 'fan set',
      tail: [
        ['arg', '50%'],
        ['flag', '--once'],
      ],
      desc: '仅本次生效, 不改预设',
    },
  ],
  envNotes: [
    {
      label: '0% ≠ 停转',
      desc: '0% 为最低起转 RPM (~1350); 停转请用 fan auto',
    },
    { label: '自动守护', desc: '持久化保存会自动装好守护, 接管合盖/唤醒' },
  ],
  exitCodes: CATALOG_ZH.exitCodes,
};

const SET_EN: HelpCatalog = {
  subtitle: 'Set Manual Fan Speed (RPM or Percent)',
  summary:
    'Saves floor (aggressive 45..63°C default; fan boost tunes); --fixed locks.',
  usageArgs: [
    'set <rpm|percent> [options]',
    'set --fan <index> <rpm|percent> [options]',
  ],
  sections: {
    usage: 'Usage',
    subcommands: 'Speed Formats',
    options: 'Options',
    examples: 'Examples',
    notes: 'Limits & Idle Stop',
    exitCodes: 'Exit Codes',
    docs: 'Docs & Source',
  },
  subcommands: [
    {
      name: '<rpm>',
      desc: 'Positive RPM in range (clamped across differing fans)',
    },
    {
      name: '<percent>%',
      desc: 'Range percent (0% = min spinning, 100% = max)',
    },
  ],
  options: [
    {
      flag: '--fan',
      arg: '<index>',
      desc: 'Target single fan index (e.g. 0 or 1)',
    },
    { flag: '--fixed', desc: 'Lock constant RPM without thermal boost' },
    {
      flag: '--once, --no-save',
      desc: 'Temporary fixed RPM without saving preset',
    },
    { flag: '--json', desc: 'Emit structured JSON output' },
    {
      flag: '--lang',
      arg: '<lang>',
      desc: 'Override language (system | en | zh)',
    },
  ],
  metaOptions: [{ flag: '-h, --help', desc: 'Show set command help' }],
  examples: [
    {
      cmd: 'fan set',
      tail: [['arg', '3000']],
      desc: 'Set 3000 RPM floor and save',
    },
    { cmd: 'fan set', tail: [['arg', '60%']], desc: 'Set 60% floor and save' },
    {
      cmd: 'fan set',
      tail: [
        ['arg', '3000'],
        ['flag', '--fixed'],
      ],
      desc: 'Lock constant 3000 RPM',
    },
    {
      cmd: 'fan set',
      tail: [
        ['arg', '50%'],
        ['flag', '--once'],
      ],
      desc: 'Temporary override only',
    },
  ],
  envNotes: [
    {
      label: '0% vs Auto',
      desc: '0% is min spinning (~1350 RPM); use fan auto to stop',
    },
    {
      label: 'Daemon Sync',
      desc: 'Persisted writes ensure LaunchDaemon lid/wake sync',
    },
  ],
  exitCodes: CATALOG_EN.exitCodes,
};

export function resolveSubcommandCatalog(
  subcommand: FanSubcommand | undefined,
  locale: Locale,
): { cat: HelpCatalog; badgeLabel: string } {
  switch (subcommand) {
    case 'persist':
      return {
        cat: t(locale, PERSIST_ZH, PERSIST_EN),
        badgeLabel: 'FAN PERSIST',
      };
    case 'set':
      return { cat: t(locale, SET_ZH, SET_EN), badgeLabel: 'FAN SET' };
    default:
      return (
        resolveSimpleSubcommandCatalog(subcommand, locale === 'zh') ?? {
          cat: t(locale, CATALOG_ZH, CATALOG_EN),
          badgeLabel: 'FAN',
        }
      );
  }
}
