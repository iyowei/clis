/**
 * `@iyowei/reel-cli` 双语帮助页渲染器 (全行严格 <= 80 显示列, 无折行, 零 ANSI 泄漏)。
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

const DOCS_URL = 'https://github.com/iyowei/clis/tree/main/packages/reel-cli';

export function renderHelpText(
  version: string,
  color: boolean,
  locale: Locale = 'zh',
): string {
  const isEn = locale === 'en';
  const s = createHelpStyles(color);

  const commands: ReadonlyArray<readonly [string, string]> = isEn
    ? [
        ['doctor', 'Check local vhs, ffmpeg, and ffprobe'],
        ['themes', 'List built-in themes and resolutions'],
        ['lang', 'Show or save language (system|en|zh)'],
        ['update', 'Upgrade CLI (--check to inspect)'],
        ['uninstall', 'Remove CLI (--dry-run/--keep-config)'],
      ]
    : [
        ['doctor', '检查本机 vhs、ffmpeg 与 ffprobe 环境'],
        ['themes', '列出内置配色主题与分辨率预设'],
        ['lang', '查看或设置显示语言 (system|en|zh)'],
        ['update', '升级 CLI 到最新版 (--check 仅检查)'],
        ['uninstall', '卸载 CLI (--dry-run / --keep-config)'],
      ];

  const options: ReadonlyArray<readonly [string, string]> = isEn
    ? [
        ['-o, --output <p>', 'Output file (.mp4/.webm/.gif, multi)'],
        ['--cmd <command>', 'Record command directly (repeatable)'],
        ['--setup <cmd>', 'Hidden setup command for --cmd mode'],
        ['-r, --resolution', '720p|1080p|1440p|4k or WxH (1080p)'],
        ['--fps <n>', 'Frame rate 10..60 (default 30)'],
        ['--chrome <mode>', 'Frame style: macos | none (macos)'],
        ['--theme <name>', 'Terminal theme (default TokyoNight)'],
        ['--bg <hex>', 'Backdrop hex color (default #0f111a)'],
        ['--font <family>', 'Terminal font family'],
        ['--font-size <px>', 'Font size (auto-scaled by canvas)'],
        ['--crf <n>', 'Encoder CRF 0..35 (default 14)'],
        ['--preset <name>', 'x264 preset (default slow)'],
        ['--sleep <dur>', 'Pause after each --cmd (2.2s)'],
        ['--no-shadow', 'Disable macOS window drop shadow'],
        ['-e, --env <K=V>', 'Pass env var to recording shell'],
        ['--demo-lang <v>', 'Demo target locale (system|zh|en)'],
        ['--dry-run', 'Preview render plan and tape only'],
        ['--json', 'Emit structured JSON output'],
        ['--lang <val>', 'CLI language override (system|en|zh)'],
        ['-V, --version', 'Print version'],
        ['-h, --help', 'Show this help'],
      ]
    : [
        ['-o, --output <p>', '输出路径 (.mp4/.webm/.gif, 可多传)'],
        ['--cmd <command>', '免写 tape 直接录命令 (可重复传)'],
        ['--setup <cmd>', '隐藏初始化命令 (用于 --cmd 模式)'],
        ['-r, --resolution', '720p|1080p|1440p|4k 或 WxH (1080p)'],
        ['--fps <n>', '输出帧率 10..60 (默认 30)'],
        ['--chrome <mode>', '外框样式: macos | none (默认 macos)'],
        ['--theme <name>', '配色主题 (默认沿用 tape/TokyoNight)'],
        ['--bg <hex>', '舞台背景色十六进制 (默认 #0f111a)'],
        ['--font <family>', '终端字体族名称'],
        ['--font-size <px>', '终端字号 (默认按分辨率自适应)'],
        ['--crf <n>', '编码质量 CRF 0..35 (默认 14)'],
        ['--preset <name>', 'x264 预设 (默认 slow)'],
        ['--sleep <dur>', '--cmd 每条命令后停顿 (默认 2.2s)'],
        ['--no-shadow', '关闭浮窗柔和阴影与高光描边'],
        ['-e, --env <K=V>', '向录屏子进程透传环境变量 (可重复)'],
        ['--demo-lang <v>', '录制内容语言 (system | zh | en)'],
        ['--dry-run', '只预览渲染计划与 tape, 不执行录制'],
        ['--json', '输出结构化 JSON 结果'],
        ['--lang <val>', '覆盖界面语言 (system | en | zh)'],
        ['-V, --version', '输出版本号'],
        ['-h, --help', '显示本帮助'],
      ];

  const examples: ReadonlyArray<readonly [string, string]> = isEn
    ? [
        ['reel demo.tape', 'Render 1080p 30fps demo.mp4'],
        ['reel demo.tape -o out.mp4 -o out.gif', 'Export MP4 + GIF in one'],
        ['reel --cmd "fan max" -o fan.mp4', 'Record without .tape file'],
        ['reel demo.tape --demo-lang zh', 'Record Chinese demo video'],
      ]
    : [
        ['reel demo.tape', '渲染 1080P 30fps 高清 demo.mp4'],
        ['reel demo.tape -o a.mp4 -o a.gif', '一次录屏同时导出 MP4 与 GIF'],
        ['reel --cmd "fan max" -o fan.mp4', '免写 .tape 直接录制命令'],
        ['reel demo.tape --demo-lang zh', '以中文环境录制高清演示视频'],
      ];

  const descCol = computeHelpDescColumn(
    [
      ...commands.map(([k]) => k),
      ...options.map(([k]) => k),
      ...examples.map(([k]) => k),
      '0',
      '1',
    ],
    2,
  );

  const badge = s.badge(`${HELP_BAR_BLOCK} REEL `);
  const subtitle = isEn
    ? 'HD Terminal Demo Video & GIF Renderer'
    : '高清终端演示视频与 GIF 渲染器';

  const lines: string[] = [
    '',
    `  ${badge}  ${s.bold(subtitle)} ${s.dim(`v${version}`)}`,
    `  ${s.dim(HELP_RULE)}`,
    '',
    `  ${s.section(t(locale, '用法', 'Usage'))}`,
    `    ${s.bold('reel')} ${s.dim(t(locale, '<demo.tape> [选项]', '<demo.tape> [options]'))}`,
    `    ${s.bold('reel')} ${s.dim(t(locale, '--cmd "<命令>" [-o out.mp4] [选项]', '--cmd "<command>" [-o out.mp4] [options]'))}`,
    `    ${s.bold('reel')} ${s.dim(t(locale, '<子命令> [选项]', '<command> [options]'))}`,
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
      exitZeroDesc: t(locale, '执行成功', 'Success'),
      exitOneDesc: t(
        locale,
        '参数、依赖或编码失败',
        'Invalid args, missing tool, or error',
      ),
      docsUrl: DOCS_URL,
    }),
  ];

  return lines.join('\n');
}
