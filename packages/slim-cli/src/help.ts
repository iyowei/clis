/**
 * `@iyowei/slim-cli` 帮助渲染（中英双语、单行显示宽度 <= 80 列、`NO_COLOR` 下零 ANSI）。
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

export const BIN = 'slim';
export const DOCS_URL =
  'https://github.com/iyowei/clis/tree/main/packages/slim-cli';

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
    ? [['<path...>', 'Image files or directories (PNG/JPEG/WebP/AVIF)']]
    : [['<path...>', '图片文件或目录路径 (PNG/JPEG/WebP/AVIF)']];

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
        ['-o, --out <path>', 'Output dir or file (default: in-place)'],
        ['--lossy', 'Enable lossy mode (mozjpeg / palette PNG)'],
        ['--png-mode <mode>', 'PNG mode: lossless | palette'],
        ['--jpeg-mode <mode>', 'JPEG mode: lossless | mozjpeg'],
        ['--variants', 'Emit .avif & .webp sidecars next to output'],
        ['--variant-mode <mode>', 'Variant mode: auto | lossless | visual'],
        ['--verify', 'Verify bit-exact decoded pixels for lossless'],
        ['--jpeg-quality <n>', 'Lossy JPEG quality 1..100 (default 82)'],
        ['--webp-quality <n>', 'Lossy WebP quality 1..100 (default 80)'],
        ['--avif-quality <n>', 'Lossy AVIF quality 1..100 (default 52)'],
        ['--no-recursive', 'Skip nested subdirectories'],
        ['--concurrency <n>', 'Parallel workers 1..64 (default min(4, CPUs))'],
        ['-n, --dry-run', 'Preview savings without writing files'],
        ['--json', 'Emit machine-readable JSON output'],
        ['--lang <system|en|zh>', 'Override output language for this run'],
        ['-V, --version', 'Print version'],
        ['-h, --help', 'Show this help'],
      ]
    : [
        ['-o, --out <path>', '输出目录或文件 (默认就地原子覆盖)'],
        ['--lossy', '开启有损高压缩 (mozjpeg / 调色板 PNG)'],
        ['--png-mode <mode>', 'PNG 模式: lossless | palette'],
        ['--jpeg-mode <mode>', 'JPEG 模式: lossless | mozjpeg'],
        ['--variants', '同时生成 .avif / .webp 衍生文件'],
        ['--variant-mode <mode>', '衍生模式: auto | lossless | visual'],
        ['--verify', '对无损产物执行像素逐比特一致性核验'],
        ['--jpeg-quality <n>', '有损 JPEG 画质 1..100 (默认 82)'],
        ['--webp-quality <n>', '有损 WebP 画质 1..100 (默认 80)'],
        ['--avif-quality <n>', '有损 AVIF 画质 1..100 (默认 52)'],
        ['--no-recursive', '不递归扫描子目录'],
        ['--concurrency <n>', '并发数 1..64 (默认 min(4, CPU 核数))'],
        ['-n, --dry-run', '仅预览压缩收益，不写磁盘'],
        ['--json', '输出结构化 JSON 结果 (便于脚本与 AI)'],
        ['--lang <system|en|zh>', '单次覆盖输出语言 (默认 system)'],
        ['-V, --version', '输出版本号'],
        ['-h, --help', '显示本帮助'],
      ];

  const descCol = computeHelpDescColumn([
    ...args.map(([k]) => k),
    ...commands.map(([k]) => k),
    ...options.map(([k]) => k),
    '0',
    '1',
  ]);

  const desc = isEn
    ? 'Lossless-first image compressor (PNG, JPEG, AVIF, WebP)'
    : '默认 100% 数学无损的图片压缩工具 (PNG / JPEG / AVIF / WebP)';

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
    `    ${BIN} <path...> ${t(locale, '[选项]', '[options]')}`,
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
    `  ${s.section(t(locale, '示例', 'Examples'))}`,
    `    ${s.dim(`${BIN} photo.png --verify`)}`,
    `    ${s.dim(`${BIN} ./assets --variants -o ./dist/assets`)}`,
    `    ${s.dim(`${BIN} ./photos --lossy --dry-run --json`)}`,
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
