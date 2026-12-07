/**
 * `@iyowei/rim-cli` 双语帮助文案目录 (中英两份独立结构, 零运行期拼接, 严格 <= 80 列)。
 */

export interface HelpCatalog {
  readonly subtitle: string;
  readonly summary: string;
  readonly sections: {
    readonly usage: string;
    readonly subcommands: string;
    readonly options: string;
    readonly examples: string;
    readonly notes: string;
    readonly exitCodes: string;
    readonly docs: string;
  };
  readonly usageArgs: readonly string[];
  readonly subcommands: ReadonlyArray<{
    readonly name: string;
    readonly desc: string;
  }>;
  readonly options: ReadonlyArray<{
    readonly flag: string;
    readonly arg?: string;
    readonly desc: string;
  }>;
  readonly examples: ReadonlyArray<{
    readonly cmd: string;
    readonly tail?: ReadonlyArray<readonly ['arg' | 'flag', string]>;
    readonly desc: string;
  }>;
  readonly notes: ReadonlyArray<{
    readonly label: string;
    readonly desc: string;
  }>;
  readonly exitCodes: ReadonlyArray<{
    readonly label: string;
    readonly tone: 'green' | 'red' | 'amber';
    readonly desc: string;
  }>;
}

export const CATALOG_ZH: HelpCatalog = {
  subtitle: '全链路黑盒站点体检与上线门禁',
  summary:
    '内置 Lighthouse/axe-core + 协议/H3/TLS + CSP3 + 冒烟/全链扫描 + H2 压测。',
  sections: {
    usage: '用法',
    subcommands: '子命令',
    options: '选项',
    examples: '示例',
    notes: '使用须知',
    exitCodes: '退出码',
    docs: '文档与源码',
  },
  usageArgs: ['[url] [选项]', '<子命令> [选项]'],
  subcommands: [
    { name: 'audit [url]', desc: '运行五大探针站点体检与门禁 (默认命令)' },
    { name: 'doctor', desc: '只读探测运行时、Lighthouse、Chrome 与外部适配器' },
    { name: 'init', desc: '生成极简 .rim.json (--yes / --force)' },
    { name: 'baseline', desc: '管理域名历史水位线 (list | diff | prune)' },
    { name: 'lang', desc: '查看或保存显示语言 (system | en | zh)' },
    { name: 'update', desc: '自动识别安装器升级到最新版 (--check 仅检查)' },
    {
      name: 'uninstall',
      desc: '彻底卸载 CLI 与配置 (--dry-run / --keep-config)',
    },
  ],
  options: [
    { flag: '-c, --config', arg: '<path>', desc: '指定配置文件路径' },
    { flag: '--url', arg: '<url>', desc: '审计目标 URL (仅支持 http/https)' },
    { flag: '--local', desc: '强制启动本地桥接服务 (跳过 config.baseUrl)' },
    { flag: '--path', arg: '<route>', desc: '待测子路径 (可重复传入多次)' },
    { flag: '--serve-dir', arg: '<dir>', desc: '内置静态服务桥接指定目录' },
    { flag: '--bridge', arg: '<file>', desc: '进程内模块桥接文件' },
    { flag: '--start', arg: '<cmd>', desc: '外部启动命令桥接 (自动注入 PORT)' },
    { flag: '--preset', arg: '<mode>', desc: '探针档位: quick | ci | full' },
    {
      flag: '--site-profile',
      arg: '<p>',
      desc: '显式站点画像: landing | app | docs-spa',
    },
    {
      flag: '--device',
      arg: '<mode>',
      desc: '设备档位: mobile | desktop | both',
    },
    {
      flag: '--only',
      arg: '<list>',
      desc: '仅跑指定探针 (proto,sec,perf,quality,load)',
    },
    { flag: '--skip', arg: '<list>', desc: '跳过指定探针 (显式标记 disabled)' },
    {
      flag: '--rule',
      arg: '<id>',
      desc: '单条靶向复测规则 (可重复或逗号分隔)',
    },
    { flag: '--strict', desc: 'CI 严格门禁 (超标、意外 SKIP 或零检查退 1)' },
    { flag: '--min-perf', arg: '<0-100>', desc: '性能最低分覆盖' },
    { flag: '--min-a11y', arg: '<0-100>', desc: '无障碍最低分覆盖' },
    { flag: '--min-bp', arg: '<0-100>', desc: '最佳实践最低分覆盖' },
    { flag: '--min-seo', arg: '<0-100>', desc: 'SEO 最低分覆盖' },
    { flag: '--max-long-tasks', arg: '<n>', desc: '主线程长任务 (>50ms) 上限' },
    {
      flag: '--mobile-min-perf',
      arg: '<n>',
      desc: '移动端性能最低分覆盖 (0-100)',
    },
    {
      flag: '--desktop-min-perf',
      arg: '<n>',
      desc: '桌面端性能最低分覆盖 (0-100)',
    },
    {
      flag: '--mobile-max-long-tasks',
      arg: '<n>',
      desc: '移动端长任务 (>50ms) 上限覆盖',
    },
    {
      flag: '--desktop-max-long-tasks',
      arg: '<n>',
      desc: '桌面端长任务 (>50ms) 上限覆盖',
    },
    { flag: '--cpu-slowdown', arg: '<n>', desc: 'CPU 节流倍率覆盖 (0.5-20)' },
    { flag: '--cold-gpu', desc: '禁用 GPU 着色器磁盘缓存 (冷启动基线)' },
    {
      flag: '--noise-retries',
      arg: '<0-5>',
      desc: '性能噪声边缘失败自动串行重跑次数',
    },
    {
      flag: '--out-dir',
      arg: '<dir>',
      desc: 'Lighthouse 报告目录 (默认 dist/lighthouse)',
    },
    { flag: '--no-report', desc: '跳过 Lighthouse HTML/JSON 写盘' },
    { flag: '--html', arg: '<path>', desc: '输出自包含单文件 HTML 摘要报告' },
    { flag: '--save-baseline', desc: '存档本次指标到 ~/.cache/rim' },
    { flag: '--diff', desc: '与该域名上一次基线对比输出 delta' },
    { flag: '--allow-load', desc: '允许对非回环公网目标执行受控短时压测' },
    { flag: '--keep', arg: '<n>', desc: 'baseline prune 保留最新记录数' },
    { flag: '--chrome-path', arg: '<path>', desc: '显式指定 Chrome 绝对路径' },
    { flag: '--timeout', arg: '<sec>', desc: '单阶段超时秒数 (1-600)' },
    { flag: '-y, --yes', desc: '非交互确认 (init / uninstall)' },
    { flag: '--force', desc: '覆盖已有配置文件 (init)' },
    { flag: '--json', desc: '输出确定性 JSON 信封 (适配脚本与 AI)' },
    {
      flag: '--lang',
      arg: '<lang>',
      desc: '单次覆盖输出语言 (system | en | zh)',
    },
    { flag: '-V, --version', desc: '输出版本号' },
    { flag: '-h, --help', desc: '显示本帮助' },
  ],
  examples: [
    { cmd: 'rim', desc: '自动发现 .rim.json 或静态目录跑 ci 门禁' },
    {
      cmd: 'rim',
      tail: [
        ['flag', '--preset'],
        ['arg', 'ci'],
        ['flag', '--strict'],
      ],
      desc: 'CI 严格门禁 (proto + sec + perf)',
    },
    {
      cmd: 'rim',
      tail: [
        ['arg', 'https://example.com'],
        ['flag', '--preset'],
        ['arg', 'quick'],
      ],
      desc: '零浏览器极速体检协议、压缩与安全头',
    },
    {
      cmd: 'rim',
      tail: [
        ['flag', '--only'],
        ['arg', 'quality'],
        ['flag', '--strict'],
      ],
      desc: '仅跑 CDP 冒烟、死链与页内锚点检查',
    },
    {
      cmd: 'rim',
      tail: [
        ['arg', 'doctor'],
        ['flag', '--json'],
      ],
      desc: 'JSON 只读探测运行时、Chrome 与 5 类适配器',
    },
  ],
  notes: [
    {
      label: '零前置',
      desc: '内置 Lighthouse/axe-core/TLS/H2 压测/链接扫描, 装即能用。',
    },
    {
      label: '压测护栏',
      desc: '公网压测须带 --allow-load 且硬编码并发/时长上限。',
    },
    {
      label: '防假绿',
      desc: '--strict 将缺失得分、意外 SKIP 或零检查均判失败。',
    },
  ],
  exitCodes: [
    { label: '0', tone: 'green', desc: '门禁通过或查询成功' },
    {
      label: '1',
      tone: 'red',
      desc: '参数非法、运行故障或 --strict 门禁未通过',
    },
    { label: '130', tone: 'amber', desc: 'Ctrl+C (SIGINT) 中断并已清理子进程' },
  ],
};

export const CATALOG_EN: HelpCatalog = {
  subtitle: 'Full-Stack Website Audit & Release Gate',
  summary:
    'Bundled Lighthouse/axe-core + proto/H3/TLS + CSP3 + links + H2 load.',
  sections: {
    usage: 'Usage',
    subcommands: 'Commands',
    options: 'Options',
    examples: 'Examples',
    notes: 'Notes',
    exitCodes: 'Exit Codes',
    docs: 'Docs & Source',
  },
  usageArgs: ['[url] [options]', '<command> [options]'],
  subcommands: [
    { name: 'audit [url]', desc: 'Run 5-probe website audit & gate (default)' },
    { name: 'doctor', desc: 'Inspect runtime, Lighthouse, Chrome & adapters' },
    { name: 'init', desc: 'Create starter .rim.json (--yes / --force)' },
    { name: 'baseline', desc: 'Manage host baselines (list | diff | prune)' },
    { name: 'lang', desc: 'Show or save display language (system | en | zh)' },
    { name: 'update', desc: 'Upgrade via detected installer (--check only)' },
    {
      name: 'uninstall',
      desc: 'Remove CLI and config (--dry-run / --keep-config)',
    },
  ],
  options: [
    { flag: '-c, --config', arg: '<path>', desc: 'Path to rim config' },
    { flag: '--url', arg: '<url>', desc: 'Target URL to audit (http/https)' },
    { flag: '--local', desc: 'Force local bridge launch (skip baseUrl)' },
    {
      flag: '--path',
      arg: '<route>',
      desc: 'Route path to audit (repeatable)',
    },
    { flag: '--serve-dir', arg: '<dir>', desc: 'Serve dir via static bridge' },
    { flag: '--bridge', arg: '<file>', desc: 'In-process module bridge file' },
    { flag: '--start', arg: '<cmd>', desc: 'Command bridge (injects PORT)' },
    {
      flag: '--preset',
      arg: '<mode>',
      desc: 'Probe preset: quick | ci | full',
    },
    {
      flag: '--site-profile',
      arg: '<p>',
      desc: 'Site profile: landing | app | docs-spa',
    },
    {
      flag: '--device',
      arg: '<mode>',
      desc: 'Device profile: mobile | desktop | both',
    },
    {
      flag: '--only',
      arg: '<list>',
      desc: 'Run only probes (proto,sec,perf,quality,load)',
    },
    { flag: '--skip', arg: '<list>', desc: 'Disable selected probes' },
    {
      flag: '--rule',
      arg: '<id>',
      desc: 'Targeted single-rule replay (repeatable)',
    },
    { flag: '--strict', desc: 'CI strict gate (fail on thresholds / SKIP)' },
    { flag: '--min-perf', arg: '<0-100>', desc: 'Min performance score' },
    { flag: '--min-a11y', arg: '<0-100>', desc: 'Min accessibility score' },
    { flag: '--min-bp', arg: '<0-100>', desc: 'Min best-practices score' },
    { flag: '--min-seo', arg: '<0-100>', desc: 'Min SEO score' },
    {
      flag: '--max-long-tasks',
      arg: '<n>',
      desc: 'Max main-thread long tasks (>50ms)',
    },
    {
      flag: '--mobile-min-perf',
      arg: '<n>',
      desc: 'Mobile min performance score (0-100)',
    },
    {
      flag: '--desktop-min-perf',
      arg: '<n>',
      desc: 'Desktop min performance score (0-100)',
    },
    {
      flag: '--mobile-max-long-tasks',
      arg: '<n>',
      desc: 'Mobile max long tasks (>50ms)',
    },
    {
      flag: '--desktop-max-long-tasks',
      arg: '<n>',
      desc: 'Desktop max long tasks (>50ms)',
    },
    { flag: '--cpu-slowdown', arg: '<n>', desc: 'CPU slowdown (0.5-20)' },
    { flag: '--cold-gpu', desc: 'Disable GPU shader disk cache' },
    {
      flag: '--noise-retries',
      arg: '<0-5>',
      desc: 'Sequential retries on borderline perf fail',
    },
    { flag: '--out-dir', arg: '<dir>', desc: 'Lighthouse report output dir' },
    { flag: '--no-report', desc: 'Skip writing Lighthouse HTML/JSON files' },
    {
      flag: '--html',
      arg: '<path>',
      desc: 'Write self-contained HTML summary',
    },
    { flag: '--save-baseline', desc: 'Save metrics to ~/.cache/rim' },
    { flag: '--diff', desc: 'Diff against previous host baseline' },
    { flag: '--allow-load', desc: 'Allow bounded load probe on public host' },
    { flag: '--keep', arg: '<n>', desc: 'Entries to keep on baseline prune' },
    { flag: '--chrome-path', arg: '<path>', desc: 'Explicit Chrome binary' },
    { flag: '--timeout', arg: '<sec>', desc: 'Per-stage timeout (1-600s)' },
    { flag: '-y, --yes', desc: 'Non-interactive confirm (init / uninstall)' },
    { flag: '--force', desc: 'Overwrite existing config file (init)' },
    { flag: '--json', desc: 'Emit deterministic JSON envelope' },
    {
      flag: '--lang',
      arg: '<lang>',
      desc: 'Override output language (system | en | zh)',
    },
    { flag: '-V, --version', desc: 'Print version' },
    { flag: '-h, --help', desc: 'Show this help' },
  ],
  examples: [
    { cmd: 'rim', desc: 'Auto-detect .rim.json or static dir' },
    {
      cmd: 'rim',
      tail: [
        ['flag', '--preset'],
        ['arg', 'ci'],
        ['flag', '--strict'],
      ],
      desc: 'CI strict gate (proto + sec + perf)',
    },
    {
      cmd: 'rim',
      tail: [
        ['arg', 'https://example.com'],
        ['flag', '--preset'],
        ['arg', 'quick'],
      ],
      desc: 'Zero-browser fast proto + sec audit',
    },
    {
      cmd: 'rim',
      tail: [
        ['flag', '--only'],
        ['arg', 'quality'],
        ['flag', '--strict'],
      ],
      desc: 'Run CDP smoke, dead-link & anchor checks only',
    },
    {
      cmd: 'rim',
      tail: [
        ['arg', 'doctor'],
        ['flag', '--json'],
      ],
      desc: 'Read-only JSON check for runtime & adapters',
    },
  ],
  notes: [
    {
      label: 'Bundled',
      desc: 'Ships Lighthouse, axe-core, native TLS, H2 load & link scan.',
    },
    {
      label: 'Load guard',
      desc: 'Public load requires --allow-load with hardcoded caps.',
    },
    {
      label: 'Strict',
      desc: '--strict fails on missing scores, SKIP, or zero checks.',
    },
  ],
  exitCodes: [
    { label: '0', tone: 'green', desc: 'Gate passed or query succeeded' },
    {
      label: '1',
      tone: 'red',
      desc: 'Invalid args, runtime error, or strict failure',
    },
    { label: '130', tone: 'amber', desc: 'Cancelled via Ctrl+C (SIGINT)' },
  ],
};
