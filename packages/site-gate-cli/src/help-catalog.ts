/**
 * `@iyowei/site-gate-cli` 双语帮助文案目录 (中英两份独立结构, 零运行期拼接)。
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
  subtitle: '站点质量门禁 (Bun 优先)',
  summary:
    '零前置安装内置可编程 Lighthouse + HTTP 安全头 + 原生 Chrome CDP 冒烟门禁。',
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
    { name: 'audit [url]', desc: '运行站点质量门禁 (默认命令)' },
    { name: 'doctor', desc: '只读排查运行时、Lighthouse、Chrome 与默认桥接' },
    { name: 'init', desc: '生成起步 site-gate.config.json (--yes / --force)' },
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
    { flag: '--path', arg: '<path>', desc: '本地桥接初始访问路径 (默认 /)' },
    {
      flag: '--serve-dir',
      arg: '<dir>',
      desc: '用默认内置静态服务桥接指定目录',
    },
    {
      flag: '--bridge',
      arg: '<file>',
      desc: '进程内模块桥接文件 (fetch/factory)',
    },
    {
      flag: '--start',
      arg: '<cmd>',
      desc: '外部服务启动命令桥接 (自动注入 PORT)',
    },
    {
      flag: '--preset',
      arg: '<mode>',
      desc: 'Lighthouse 档位: mobile | desktop | both',
    },
    {
      flag: '--only',
      arg: '<list>',
      desc: '仅运行指定闸门 (http,lighthouse,smoke)',
    },
    { flag: '--skip', arg: '<list>', desc: '跳过指定闸门 (显式标记 disabled)' },
    { flag: '--strict', desc: 'CI 严格门禁 (超标、意外 SKIP 或零检查退 1)' },
    { flag: '--min-perf', arg: '<0-100>', desc: '性能最低分覆盖' },
    { flag: '--min-a11y', arg: '<0-100>', desc: '无障碍最低分覆盖' },
    { flag: '--min-bp', arg: '<0-100>', desc: '最佳实践最低分覆盖' },
    { flag: '--min-seo', arg: '<0-100>', desc: 'SEO 最低分覆盖' },
    { flag: '--max-long-tasks', arg: '<n>', desc: '主线程长任务 (>50ms) 上限' },
    { flag: '--cpu-slowdown', arg: '<n>', desc: 'CPU 节流倍率覆盖 (0.5-20)' },
    { flag: '--cold-gpu', desc: '禁用 GPU 着色器磁盘缓存 (冷启动基线)' },
    {
      flag: '--out-dir',
      arg: '<dir>',
      desc: 'Lighthouse 报告目录 (默认 dist/lighthouse)',
    },
    { flag: '--no-report', desc: '跳过 HTML/JSON 报告写盘' },
    {
      flag: '--chrome-path',
      arg: '<path>',
      desc: '显式指定 Chrome/Chromium 绝对路径',
    },
    {
      flag: '--timeout',
      arg: '<sec>',
      desc: '单阶段超时秒数 (1-600, 默认 60)',
    },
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
    {
      cmd: 'site-gate',
      desc: '零配置自动发现本地配置或静态产物并跑门禁',
    },
    {
      cmd: 'site-gate',
      tail: [['flag', '--strict']],
      desc: 'CI 严格门禁 (拦截低分、长任务与意外 SKIP)',
    },
    {
      cmd: 'site-gate',
      tail: [['arg', 'https://example.com']],
      desc: '直接审计线上或已运行的站点 URL',
    },
    {
      cmd: 'site-gate',
      tail: [
        ['flag', '--only'],
        ['arg', 'smoke'],
        ['flag', '--strict'],
      ],
      desc: '仅运行 Chrome CDP 运行时冒烟与 E2E 步骤',
    },
    {
      cmd: 'site-gate',
      tail: [
        ['arg', 'doctor'],
        ['flag', '--json'],
      ],
      desc: '以 JSON 只读体检运行时、Lighthouse 与 Chrome',
    },
  ],
  notes: [
    {
      label: '零前置',
      desc: '已随包内置锁定版可编程 lighthouse, 无需全局安装。',
    },
    {
      label: '默认桥接',
      desc: '无配置时自动探测 dist/web 等目录并启动内置静态服务。',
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
  subtitle: 'Site Quality Gate (Bun-First)',
  summary:
    'Bundled programmatic Lighthouse + HTTP headers + zero-dep Chrome CDP smoke gate.',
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
    {
      name: 'audit [url]',
      desc: 'Run full site quality gate (default command)',
    },
    {
      name: 'doctor',
      desc: 'Inspect runtime, Lighthouse, Chrome & default bridge',
    },
    {
      name: 'init',
      desc: 'Create starter site-gate.config.json (--yes / --force)',
    },
    { name: 'lang', desc: 'Show or save display language (system | en | zh)' },
    { name: 'update', desc: 'Upgrade via detected installer (--check only)' },
    {
      name: 'uninstall',
      desc: 'Remove CLI and config (--dry-run / --keep-config)',
    },
  ],
  options: [
    {
      flag: '-c, --config',
      arg: '<path>',
      desc: 'Path to site-gate config file',
    },
    {
      flag: '--url',
      arg: '<url>',
      desc: 'Target URL to audit (http/https only)',
    },
    {
      flag: '--path',
      arg: '<path>',
      desc: 'Initial local bridge path (default /)',
    },
    {
      flag: '--serve-dir',
      arg: '<dir>',
      desc: 'Serve directory via built-in static bridge',
    },
    {
      flag: '--bridge',
      arg: '<file>',
      desc: 'In-process module bridge (fetch/factory)',
    },
    {
      flag: '--start',
      arg: '<cmd>',
      desc: 'External server command bridge (sets PORT)',
    },
    {
      flag: '--preset',
      arg: '<mode>',
      desc: 'Lighthouse preset: mobile | desktop | both',
    },
    {
      flag: '--only',
      arg: '<list>',
      desc: 'Run only selected gates (http,lighthouse,smoke)',
    },
    {
      flag: '--skip',
      arg: '<list>',
      desc: 'Disable selected gates (marked disabled)',
    },
    { flag: '--strict', desc: 'CI strict gate (fails on thresholds or SKIP)' },
    {
      flag: '--min-perf',
      arg: '<0-100>',
      desc: 'Override minimum performance score',
    },
    {
      flag: '--min-a11y',
      arg: '<0-100>',
      desc: 'Override minimum accessibility score',
    },
    {
      flag: '--min-bp',
      arg: '<0-100>',
      desc: 'Override minimum best-practices score',
    },
    { flag: '--min-seo', arg: '<0-100>', desc: 'Override minimum SEO score' },
    {
      flag: '--max-long-tasks',
      arg: '<n>',
      desc: 'Max main-thread long tasks (>50ms)',
    },
    {
      flag: '--cpu-slowdown',
      arg: '<n>',
      desc: 'Override CPU slowdown multiplier (0.5-20)',
    },
    { flag: '--cold-gpu', desc: 'Disable GPU shader disk cache' },
    {
      flag: '--out-dir',
      arg: '<dir>',
      desc: 'Report output dir (default dist/lighthouse)',
    },
    { flag: '--no-report', desc: 'Skip writing HTML/JSON Lighthouse reports' },
    {
      flag: '--chrome-path',
      arg: '<path>',
      desc: 'Explicit absolute Chrome/Chromium path',
    },
    {
      flag: '--timeout',
      arg: '<sec>',
      desc: 'Per-stage timeout in seconds (1-600)',
    },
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
    {
      cmd: 'site-gate',
      desc: 'Auto-detect config or static dir and run gate',
    },
    {
      cmd: 'site-gate',
      tail: [['flag', '--strict']],
      desc: 'CI strict gate (blocks low scores & SKIP)',
    },
    {
      cmd: 'site-gate',
      tail: [['arg', 'https://example.com']],
      desc: 'Audit a remote or running site URL',
    },
    {
      cmd: 'site-gate',
      tail: [
        ['flag', '--only'],
        ['arg', 'smoke'],
        ['flag', '--strict'],
      ],
      desc: 'Run Chrome CDP runtime smoke & E2E steps only',
    },
    {
      cmd: 'site-gate',
      tail: [
        ['arg', 'doctor'],
        ['flag', '--json'],
      ],
      desc: 'Read-only JSON diagnostics for runtime & Chrome',
    },
  ],
  notes: [
    {
      label: 'Bundled',
      desc: 'Ships pinned programmatic lighthouse; zero global setup.',
    },
    {
      label: 'Auto-bridge',
      desc: 'Auto-serves dist/web or dist when no config is present.',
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
