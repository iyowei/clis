/**
 * `@iyowei/doze-cli` 双语帮助页静态文案词典。
 */

export interface HelpCatalog {
  subtitle: string;
  summary: string;
  usageArgs: readonly string[];
  sections: {
    usage: string;
    subcommands: string;
    options: string;
    examples: string;
    notes: string;
    exitCodes: string;
    docs: string;
  };
  subcommands: ReadonlyArray<{ name: string; desc: string }>;
  options: ReadonlyArray<{ flag: string; arg?: string; desc: string }>;
  examples: ReadonlyArray<{
    cmd: string;
    tail?: ReadonlyArray<readonly ['arg' | 'flag', string]>;
    desc: string;
  }>;
  notes: ReadonlyArray<{ label: string; desc: string }>;
  exitCodes: ReadonlyArray<{
    label: string;
    tone: 'green' | 'amber' | 'red';
    desc: string;
  }>;
}

export const CATALOG_ZH: HelpCatalog = {
  subtitle: '跨平台远程休眠工具 (Windows / Linux / macOS)',
  summary:
    '零配置直连 ~/.ssh/config 别名或 user@host 触发远程休眠, 脱离延迟防断链并轮询确认下线。',
  usageArgs: ['[<target>] [选项]', '<command> [args] [选项]'],
  sections: {
    usage: '用法',
    subcommands: '子命令',
    options: '选项',
    examples: '示例',
    notes: '使用须知',
    exitCodes: '退出码',
    docs: '文档与源码',
  },
  subcommands: [
    {
      name: '[<target>]',
      desc: '休眠指定 SSH 目标或已保存别名 (省略时休眠默认主机)',
    },
    { name: 'list', desc: '查看已保存的可选主机配置与默认目标' },
    { name: 'init', desc: '引导保存主机别名、系统类型与默认目标 (可选)' },
    {
      name: 'doctor [<target>]',
      desc: '只读排查 SSH、休眠权限与活跃唤醒锁 (绝不休眠)',
    },
    { name: 'lang [lang]', desc: '查看或固定显示语言 (system | en | zh)' },
    {
      name: 'update',
      desc: '检查或升级 doze 到最新版 (--check 只检查不更新)',
    },
    {
      name: 'uninstall',
      desc: '彻底卸载 doze 与配置 (--dry-run 预览 / --keep-config)',
    },
  ],
  options: [
    {
      flag: '-c, --config',
      arg: '<path>',
      desc: '指定可选配置文件路径 (优先于 DOZE_CONFIG)',
    },
    {
      flag: '-o, --os',
      arg: '<os>',
      desc: '远端系统类型 (auto | windows | linux | macos)',
    },
    {
      flag: '--hibernate',
      desc: '进入深度休眠 S4 (支持 Windows / Linux; macOS 拒绝)',
    },
    {
      flag: '-d, --delay',
      arg: '<sec>',
      desc: '远端脱离触发延迟秒数 (0-600, 默认 1.5 秒)',
    },
    {
      flag: '-t, --timeout',
      arg: '<sec>',
      desc: '等待确认主机下线的最长秒数 (1-300, 默认 30 秒)',
    },
    {
      flag: '--ssh-timeout',
      arg: '<sec>',
      desc: '单次 SSH 连接与执行超时秒数 (2-60, 默认 10 秒)',
    },
    {
      flag: '-H, --host',
      arg: '<host>',
      desc: '显式覆盖下线确认的 TCP 探测主机地址',
    },
    {
      flag: '-p, --port',
      arg: '<port>',
      desc: '显式覆盖下线确认的 TCP 探测端口 (默认取 ssh -G)',
    },
    {
      flag: '--no-wait',
      desc: '远端受理休眠后立刻退出, 不等待下线确认',
    },
    {
      flag: '--dry-run',
      desc: '只预览目标解析与将执行的休眠方案, 绝不下发休眠',
    },
    {
      flag: '--force',
      desc: '跳过离线预检强制经 SSH 下发; init 下允许覆盖同名项',
    },
    {
      flag: '--name',
      arg: '<alias>',
      desc: '配合 doze init 免交互指定保存的主机别名',
    },
    {
      flag: '--ssh',
      arg: '<target>',
      desc: '配合 doze init 指定 SSH 目标 (缺省同 --name)',
    },
    {
      flag: '--default',
      desc: '配合 doze init 保存后设为默认休眠目标',
    },
    {
      flag: '-y, --yes',
      desc: '配合 doze init 或 uninstall 跳过交互确认',
    },
    {
      flag: '--json',
      desc: '输出 JSON 结构化结果 (方便脚本与 Agent 解析)',
    },
    {
      flag: '--lang',
      arg: '<system|en|zh>',
      desc: '仅本次运行临时切换显示语言',
    },
    { flag: '-V, --version', desc: '显示版本号并退出' },
    { flag: '-h, --help', desc: '显示本帮助信息并退出' },
  ],
  examples: [
    {
      cmd: 'doze',
      tail: [['arg', 'win']],
      desc: '免配置直连 ~/.ssh/config 的 win 睡眠并确认下线',
    },
    {
      cmd: 'doze',
      tail: [
        ['arg', 'win'],
        ['flag', '--hibernate'],
      ],
      desc: '让 win 进入深度休眠 (S4)',
    },
    {
      cmd: 'doze',
      tail: [
        ['arg', 'linux-box'],
        ['flag', '--delay'],
        ['arg', '5'],
      ],
      desc: '延迟 5 秒休眠 Linux 主机',
    },
    {
      cmd: 'doze',
      tail: [
        ['arg', 'mac'],
        ['flag', '--dry-run'],
      ],
      desc: '仅预览将执行的休眠计划',
    },
    {
      cmd: 'doze doctor',
      tail: [['arg', 'win']],
      desc: '只读排查 SSH、休眠特权与 powercfg 唤醒锁',
    },
    { cmd: 'doze init', desc: '引导保存默认目标与常用偏好 (可选)' },
  ],
  notes: [
    {
      label: '免配置优先',
      desc: '直接传 SSH 别名 (如 doze win) 或 user@host 即可使用, 无需先 init',
    },
    {
      label: '可选配置',
      desc: '~/.config/doze/config.json (Win: %APPDATA%\\doze\\config.json)',
    },
    {
      label: '免密前提',
      desc: '需先配置免密 SSH (BatchMode=yes), Windows 需具备休眠特权',
    },
    {
      label: '纯文本模式',
      desc: '设置 NO_COLOR、TERM=dumb 或管道输出时自动省略 ANSI 颜色',
    },
  ],
  exitCodes: [
    {
      label: '0',
      tone: 'green',
      desc: '已休眠 / 已离线 / 预览或无等待受理 / 只读诊断与管理命令',
    },
    {
      label: '1',
      tone: 'red',
      desc: '参数无效、权限不足、SSH 失败、模式不支持或等待下线超时',
    },
    {
      label: '130',
      tone: 'amber',
      desc: '已取消 (Ctrl+C 中断休眠流程或诊断)',
    },
  ],
};

export const CATALOG_EN: HelpCatalog = {
  subtitle: 'Cross-OS Remote Sleep via SSH (Windows / Linux / macOS)',
  summary:
    'Zero-config remote sleep using ~/.ssh/config aliases or user@host with detached delay and offline confirmation.',
  usageArgs: ['[<target>] [options]', '<command> [args] [options]'],
  sections: {
    usage: 'Usage',
    subcommands: 'Commands',
    options: 'Options',
    examples: 'Examples',
    notes: 'Notes',
    exitCodes: 'Exit Codes',
    docs: 'Docs & Source',
  },
  subcommands: [
    {
      name: '[<target>]',
      desc: 'Sleep SSH host or saved alias (uses defaultTarget if omitted)',
    },
    { name: 'list', desc: 'Show optional saved targets and defaultTarget' },
    { name: 'init', desc: 'Save a target alias, OS hint, and defaultTarget' },
    {
      name: 'doctor [<target>]',
      desc: 'Read-only check of SSH, sleep privilege, and sleep blockers',
    },
    {
      name: 'lang [lang]',
      desc: 'Show or save display language (system | en | zh)',
    },
    {
      name: 'update',
      desc: 'Upgrade CLI to latest version (--check only)',
    },
    {
      name: 'uninstall',
      desc: 'Remove CLI and config (--dry-run / --keep-config)',
    },
  ],
  options: [
    {
      flag: '-c, --config',
      arg: '<path>',
      desc: 'Use custom optional config file (overrides DOZE_CONFIG)',
    },
    {
      flag: '-o, --os',
      arg: '<os>',
      desc: 'Remote OS (auto | windows | linux | macos)',
    },
    {
      flag: '--hibernate',
      desc: 'Enter S4 hibernation (Windows / Linux; rejected on macOS)',
    },
    {
      flag: '-d, --delay',
      arg: '<sec>',
      desc: 'Detached remote delay in seconds (0-600, default 1.5)',
    },
    {
      flag: '-t, --timeout',
      arg: '<sec>',
      desc: 'Max seconds to wait for host offline (1-300, default 30)',
    },
    {
      flag: '--ssh-timeout',
      arg: '<sec>',
      desc: 'Single SSH call timeout in seconds (2-60, default 10)',
    },
    {
      flag: '-H, --host',
      arg: '<host>',
      desc: 'Explicit hostname/IP for offline TCP polling',
    },
    {
      flag: '-p, --port',
      arg: '<port>',
      desc: 'Explicit TCP port for offline polling (default ssh -G)',
    },
    {
      flag: '--no-wait',
      desc: 'Exit immediately after remote dispatch without waiting',
    },
    {
      flag: '--dry-run',
      desc: 'Preview resolved target and sleep plan without executing',
    },
    {
      flag: '--force',
      desc: 'Skip offline precheck; allow overwriting alias on init',
    },
    {
      flag: '--name',
      arg: '<alias>',
      desc: 'Target alias for non-interactive doze init',
    },
    {
      flag: '--ssh',
      arg: '<target>',
      desc: 'SSH target for doze init (defaults to --name)',
    },
    {
      flag: '--default',
      desc: 'Set saved target as defaultTarget in doze init',
    },
    {
      flag: '-y, --yes',
      desc: 'Skip confirmation in doze init / uninstall',
    },
    {
      flag: '--json',
      desc: 'Emit structured JSON report or target list',
    },
    {
      flag: '--lang',
      arg: '<system|en|zh>',
      desc: 'Override display language for this run',
    },
    { flag: '-V, --version', desc: 'Show CLI version and exit' },
    { flag: '-h, --help', desc: 'Show this help and exit' },
  ],
  examples: [
    {
      cmd: 'doze',
      tail: [['arg', 'win']],
      desc: 'Sleep ~/.ssh/config host win and wait until offline',
    },
    {
      cmd: 'doze',
      tail: [
        ['arg', 'win'],
        ['flag', '--hibernate'],
      ],
      desc: 'Put win into S4 hibernation',
    },
    {
      cmd: 'doze',
      tail: [
        ['arg', 'linux-box'],
        ['flag', '--delay'],
        ['arg', '5'],
      ],
      desc: 'Sleep a Linux host after a 5-second delay',
    },
    {
      cmd: 'doze',
      tail: [
        ['arg', 'mac'],
        ['flag', '--dry-run'],
      ],
      desc: 'Preview planned sleep action without executing',
    },
    {
      cmd: 'doze doctor',
      tail: [['arg', 'win']],
      desc: 'Read-only check of SSH, privilege, and sleep blockers',
    },
    {
      cmd: 'doze init',
      desc: 'Save optional default target and host preferences',
    },
  ],
  notes: [
    {
      label: 'Zero Config',
      desc: 'Pass any ~/.ssh/config alias (doze win) or user@host directly',
    },
    {
      label: 'Config File',
      desc: '~/.config/doze/config.json (Win: %APPDATA%\\doze\\config.json)',
    },
    {
      label: 'SSH Setup',
      desc: 'Requires passwordless SSH (BatchMode=yes) and sleep permission',
    },
    {
      label: 'Plain Output',
      desc: 'Omits ANSI codes under NO_COLOR, TERM=dumb, or non-TTY streams',
    },
  ],
  exitCodes: [
    {
      label: '0',
      tone: 'green',
      desc: 'Asleep / offline / dry-run / dispatched / management & read-only',
    },
    {
      label: '1',
      tone: 'red',
      desc: 'Validation error, SSH/permission error, unsupported mode, timeout',
    },
    {
      label: '130',
      tone: 'amber',
      desc: 'Cancelled (Ctrl+C during sleep flow or diagnostics)',
    },
  ],
};
