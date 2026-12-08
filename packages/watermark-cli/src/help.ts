/**
 * `@iyowei/watermark-cli` 帮助渲染 (中英双语, 单行显示宽度 <= 80 列, `NO_COLOR` 下零 ANSI)。
 */
import {
  HELP_RULE,
  type Locale,
  alignHelpRow,
  computeHelpDescColumn,
  createHelpStyles,
  displayWidth,
  formatExitAndDocsSection,
  t,
} from '@iyowei/cli-i18n';

export const BIN = 'watermark';
export const DOCS_URL =
  'https://github.com/iyowei/clis/tree/main/packages/watermark-cli';

type Row = readonly [string, string];

function sectionRows(
  s: ReturnType<typeof createHelpStyles>,
  title: string,
  rows: readonly Row[],
  descCol: number,
  token: boolean,
): string[] {
  return [
    `  ${s.section(title)}`,
    ...rows.map(([left, desc]) =>
      alignHelpRow(
        token ? s.token(left) : s.bold(left),
        left,
        s.dim(desc),
        descCol,
      ),
    ),
    '',
  ];
}

/** 渲染完整帮助文本 */
export function renderHelp(version: string, locale: Locale): string {
  const isEn = locale === 'en';
  const s = createHelpStyles(false);
  const args: readonly Row[] = isEn
    ? [
        ['<mark>', 'Watermark image (path or http(s) URL)'],
        ['<paper>', 'Canvas image to stamp (path or URL)'],
      ]
    : [
        ['<mark>', '水印图片 (路径或 http(s) URL)'],
        ['<paper>', '被贴图的画布图片 (路径或 URL)'],
      ];
  const commands: readonly Row[] = isEn
    ? [
        ['lang', 'Show or save display language (system | en | zh)'],
        ['update', 'Upgrade CLI via detected installer (--check only)'],
        ['uninstall', 'Remove CLI and config (--dry-run / --keep-config)'],
      ]
    : [
        ['lang', '查看或设置显示语言 (system | en | zh, 默认 system)'],
        ['update', '自动识别安装器升级到最新版 (--check 仅检查)'],
        ['uninstall', '彻底卸载 CLI 与配置 (--dry-run 预览 / --keep-config)'],
      ];
  const options: readonly Row[] = isEn
    ? [
        ['-o, --out <path>', 'Output dir or file (default ./output.<ext>)'],
        ['-s, --scale <n>', 'Watermark scale, > 0 (default 1)'],
        ['-O, --opacity <n>', 'Watermark opacity, 0 ~ 1 (default 1)'],
        ['-p, --position <pos>', 'Placement, see below (default bottom-right)'],
        ['-g, --gap <px>', 'Edge padding in pixels (default 8)'],
        ['-q, --quality <n>', 'Lossy quality 1 ~ 100 (default 92)'],
        ['--json', 'Emit machine-readable JSON output'],
        ['--lang <system|en|zh>', 'Override output language for this run'],
        ['-V, --version', 'Print version'],
        ['-h, --help', 'Show this help'],
      ]
    : [
        ['-o, --out <path>', '输出目录或文件 (默认 ./output.<后缀>)'],
        ['-s, --scale <n>', '水印缩放比例, > 0 (默认 1)'],
        ['-O, --opacity <n>', '水印透明度, 0 ~ 1 (默认 1)'],
        ['-p, --position <pos>', '摆放位置, 见下 (默认 bottom-right)'],
        ['-g, --gap <px>', '距画布边缘的像素 (默认 8)'],
        ['-q, --quality <n>', '有损格式质量 1 ~ 100 (默认 92)'],
        ['--json', '输出结构化 JSON 结果 (便于脚本与 AI 集成)'],
        ['--lang <system|en|zh>', '单次覆盖输出语言 (默认 system)'],
        ['-V, --version', '输出版本号'],
        ['-h, --help', '显示本帮助'],
      ];
  const positions: readonly Row[] = isEn
    ? [
        ['center', 'Centered (ignores --gap)'],
        ['top-left', 'Padded by --gap (alias left-top)'],
        ['top-right', 'Padded by --gap (alias right-top)'],
        ['bottom-left', 'Padded by --gap (alias left-bottom)'],
        ['bottom-right', 'Padded by --gap (alias right-bottom)'],
        ['<x>,<y>', 'Exact top-left pixel, e.g. 40,20 (may be < 0)'],
      ]
    : [
        ['center', '居中 (忽略 --gap)'],
        ['top-left', '按 --gap 留边 (别名 left-top)'],
        ['top-right', '按 --gap 留边 (别名 right-top)'],
        ['bottom-left', '按 --gap 留边 (别名 left-bottom)'],
        ['bottom-right', '按 --gap 留边 (别名 right-bottom)'],
        ['<x>,<y>', '水印左上角精确像素, 如 40,20 (可为负)'],
      ];
  const descCol = computeHelpDescColumn([
    ...args.map(([k]) => k),
    ...commands.map(([k]) => k),
    ...options.map(([k]) => k),
    ...positions.map(([k]) => k),
    '0',
    '1',
  ]);
  const desc = isEn
    ? 'High-performance image watermarking CLI powered by libvips'
    : '命令行图片水印工具 (基于 libvips 的高性能贴图)';
  const singleTitle = `  ${BIN} v${version} - ${desc}`;
  const headerLines =
    displayWidth(singleTitle) <= 80
      ? [singleTitle]
      : [`  ${BIN} v${version}`, `  ${s.dim(desc)}`];
  const lines = [
    '',
    ...headerLines,
    `  ${s.dim(HELP_RULE)}`,
    '',
    `  ${s.section(t(locale, '用法', 'Usage'))}`,
    `    ${BIN} <mark> <paper> ${t(locale, '[选项]', '[options]')}`,
    `    ${BIN} ${t(locale, '<子命令> [选项]', '<command> [options]')}`,
    '',
    ...sectionRows(s, t(locale, '参数', 'Arguments'), args, descCol, false),
    ...sectionRows(
      s,
      t(locale, '子命令', 'Commands'),
      commands,
      descCol,
      false,
    ),
    ...sectionRows(s, t(locale, '选项', 'Options'), options, descCol, true),
    ...sectionRows(
      s,
      t(locale, '摆放位置', 'Positions'),
      positions,
      descCol,
      false,
    ),
    `  ${s.section(t(locale, '示例', 'Examples'))}`,
    `    ${s.dim(`${BIN} mark.png paper.png`)}`,
    `    ${s.dim(`${BIN} mark.png paper.png -s 0.3 -O 0.8 -p center -o out/`)}`,
    '',
    ...formatExitAndDocsSection({
      locale,
      color: false,
      descCol,
      exitZeroDesc: t(locale, '执行成功', 'Success'),
      exitOneDesc: t(
        locale,
        '参数或运行期错误',
        'Invalid arguments or runtime error',
      ),
      docsUrl: DOCS_URL,
    }),
  ];
  return lines.join('\n');
}
