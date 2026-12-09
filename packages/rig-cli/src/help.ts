/**
 * `@iyowei/rig-cli` 双语帮助页渲染器 (中英全行严格 <= 80 显示列, 无折行, 零 ANSI 泄漏)。
 */
import {
  HELP_BAR_BLOCK,
  HELP_RULE,
  type Locale,
  alignHelpRow,
  computeHelpDescColumn,
  createHelpStyles,
  formatExitAndDocsSection,
  t,
} from '@iyowei/cli-i18n';

const DOCS_URL = 'https://github.com/iyowei/clis/tree/main/packages/rig-cli';

export function renderHelpText(
  version: string,
  color: boolean,
  locale: Locale = 'zh',
): string {
  const isEn = locale === 'en';
  const s = createHelpStyles(color);

  const commands: ReadonlyArray<readonly [string, string]> = isEn
    ? [
        ['doctor [dir]', 'Inspect engines, stacks, and config'],
        ['rules', 'List built-in rules (--probe <id>)'],
        ['init [dir]', 'Create starter .rig.json (--force)'],
        ['baseline [dir]', 'Show saved baseline history'],
        ['lang', 'Show or save language (system|en|zh)'],
        ['update', 'Upgrade CLI (--check to inspect)'],
        ['uninstall', 'Remove CLI (--dry-run/--keep-config)'],
      ]
    : [
        ['doctor [dir]', '诊断容器引擎、技术栈与配置文件'],
        ['rules', '列出内置检查规则 (--probe <id>)'],
        ['init [dir]', '生成默认 .rig.json 配置 (--force)'],
        ['baseline [dir]', '查看本地历史基线水位线'],
        ['lang', '查看或设置显示语言 (system|en|zh)'],
        ['update', '升级 CLI 到最新版 (--check 仅检查)'],
        ['uninstall', '卸载 CLI (--dry-run / --keep-config)'],
      ];

  const options: ReadonlyArray<readonly [string, string]> = isEn
    ? [
        ['--strict', 'Fail on any FAIL, SKIP, or 0 checks'],
        ['--preset <name>', 'Gate preset: quick | ci | full'],
        ['--only <probes>', 'Run selected probes (csv)'],
        ['--skip <probes>', 'Skip selected probes (csv)'],
        ['--rule <id>', 'Target specific rule(s) for replay'],
        ['--compose <path>', 'External/custom compose file (csv)'],
        ['--service <name>', 'Filter compose service name'],
        ['--containerfile <p>', 'Custom Containerfile path'],
        ['--stack <ids>', 'Override detected stack(s) (csv)'],
        ['--runtime', 'Run live read-only container checks'],
        ['--image <tag>', 'Image tag for --runtime check'],
        ['--save-baseline', 'Save full audit snapshot to cache'],
        ['--diff', 'Compare against latest baseline'],
        ['--config <path>', 'Explicit .rig.json config path'],
        ['--json', 'Emit Verifier Protocol v1 JSON'],
        ['--lang <val>', 'Language override (system|en|zh)'],
        ['-V, --version', 'Print version'],
        ['-h, --help', 'Show this help'],
      ]
    : [
        ['--strict', '严格门禁：遇 FAIL/SKIP/空跑即失败'],
        ['--preset <name>', '预设档位：quick | ci | full'],
        ['--only <probes>', '仅执行指定探针 (逗号分隔)'],
        ['--skip <probes>', '跳过指定探针 (逗号分隔)'],
        ['--rule <id>', '单条靶向复测 (可重复或逗号分隔)'],
        ['--compose <path>', '指定仓内或外部 infra compose 文件'],
        ['--service <name>', '仅检查 compose 中指定服务名'],
        ['--containerfile <p>', '指定自定义 Containerfile 路径'],
        ['--stack <ids>', '显式指定技术栈规则包 (逗号分隔)'],
        ['--runtime', '启用只读容器与 SIGTERM 运行态实测'],
        ['--image <tag>', '配合 --runtime 指定已有镜像标签'],
        ['--save-baseline', '将本次全量基线写入本地缓存'],
        ['--diff', '与最近基线对比输出回归差分'],
        ['--config <path>', '显式指定 .rig.json 配置文件路径'],
        ['--json', '输出协议 v1 结构化 JSON 信封'],
        ['--lang <val>', '覆盖语言 (system | en | zh)'],
        ['-V, --version', '输出版本号'],
        ['-h, --help', '显示本帮助'],
      ];

  const examples: ReadonlyArray<readonly [string, string]> = isEn
    ? [
        ['rig . --strict', 'Audit current repo in strict mode'],
        ['rig . --compose ../infra/compose.yaml', 'Include external compose'],
        ['rig . --only container --strict', 'Check Containerfile only'],
        ['rig . --rule container:non-root-user', 'Fast single-rule replay'],
        ['rig . --runtime --strict --json', 'Live read-only container gate'],
      ]
    : [
        ['rig . --strict', '严格审计当前服务端仓库'],
        ['rig . --compose ../infra/compose.yaml', '联动校验外部 infra 编排'],
        ['rig . --only container --strict', '仅校验镜像与忽略清单'],
        ['rig . --rule container:non-root-user', '秒级单条规则靶向复测'],
        ['rig . --runtime --strict --json', '拉起只读容器实测并输出 JSON'],
      ];

  const descCol = computeHelpDescColumn(
    [
      ...commands.map(([k]) => k),
      ...options.map(([k]) => k),
      ...examples.map(([k]) => k),
      '0',
      '1',
      '130',
    ],
    2,
  );

  const badge = s.badge(`${HELP_BAR_BLOCK} RIG `);
  const subtitle = isEn
    ? 'Server & Container Readiness Gate'
    : '服务端工程与容器就绪度门禁';

  const lines: string[] = [
    '',
    `  ${badge}  ${s.bold(subtitle)} ${s.dim(`v${version}`)}`,
    `  ${s.dim(HELP_RULE)}`,
    '',
    `  ${s.section(t(locale, '用法', 'Usage'))}`,
    `    ${s.bold('rig')} ${s.dim(t(locale, '[目标目录] [选项]', '[dir] [options]'))}`,
    `    ${s.bold('rig')} ${s.dim(t(locale, '<子命令> [选项]', '<command> [options]'))}`,
    '',
    `  ${s.section(t(locale, '子命令', 'Commands'))}`,
    ...commands.map(([name, desc]) =>
      alignHelpRow(s.bold(name), name, s.dim(desc), descCol),
    ),
    '',
    `  ${s.section(t(locale, '选项', 'Options'))}`,
    ...options.map(([flag, desc]) =>
      alignHelpRow(s.token(flag), flag, s.dim(desc), descCol),
    ),
    '',
    `  ${s.section(t(locale, '示例', 'Examples'))}`,
    ...examples.map(([cmd, desc]) =>
      alignHelpRow(s.bold(cmd), cmd, s.dim(desc), descCol),
    ),
    '',
    ...formatExitAndDocsSection({
      locale,
      color,
      descCol,
      exitZeroDesc: t(locale, '门禁通过或查询成功', 'Gate passed or query ok'),
      exitOneDesc: t(
        locale,
        '门禁未通过或运行错误 (130=中断)',
        'Gate failed or error (130=signal)',
      ),
      docsUrl: DOCS_URL,
    }),
  ];

  return lines.join('\n');
}
