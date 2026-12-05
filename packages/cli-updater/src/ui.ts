/**
 * `@iyowei/cli-updater` 统一终端排版、标准 SGR 配色与输出净化 (零外部依赖)。
 *
 * 与仓内 CLI 主视图共用同一套终端原生 ANSI SGR 色盘 (`1;7` 反色徽章、`1` 粗白、`2` 压暗、
 * `36` 青、`1;32` 绿、`1;31` 红、`33` 黄, 零硬编码 24-bit RGB), 自动融入用户终端明暗主题;
 * 非 TTY / NO_COLOR / TERM=dumb 下自动降级为零 ANSI 纯文本且字符骨架逐字等价。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import {
  type ColorChannels,
  type ShimmerSgrPalette,
  detectColorChannels,
  displayWidth,
  formatElapsedMs,
  paintSgr as paint,
  renderShimmerText,
  stripAnsi,
  supportsStreamColor,
} from '@iyowei/cli-tty';

export {
  type ColorChannels,
  type ShimmerSgrPalette,
  detectColorChannels,
  displayWidth,
  formatElapsedMs,
  paint,
  renderShimmerText,
  stripAnsi,
};

/** 匹配 bidi 视觉反转、零宽字符与 BOM (防止外部文本伪造或错位终端内容) */
const BIDI_AND_ZERO_WIDTH_RE =
  /[\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g;

/** 匹配全量 C0 / C1 控制字符 */
const CONTROL_CHAR_RE = /\p{Cc}/gu;

/** 顶栏色块前缀 (与 sweep 主视图同源) */
export const BAR_BLOCK = '▍';

/** 判定 stderr 是否适合渲染动态 TTY Spinner (仅真终端且未启用 NO_COLOR / dumb) */
export function stderrSupportsSpinner(
  env: NodeJS.ProcessEnv = process.env,
): boolean {
  return supportsStreamColor(process.stderr, env);
}

/**
 * 净化单行外部数据 (包名 / 路径 / 版本号 / 错误消息):
 * 剥除控制字符与 bidi/零宽字符, 折叠换行与连续空白, 防止终端逃逸与劈行注入。
 */
export function sanitizeText(raw: string): string {
  return stripAnsi(raw)
    .replace(BIDI_AND_ZERO_WIDTH_RE, '')
    .replace(CONTROL_CHAR_RE, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

/**
 * 清洗并截断子进程多行尾部日志 (仅失败时展开):
 * 先剥除子进程自带 ANSI 颜色序列, 再按行剥控制符与 bidi 字符, 保留最新若干有效行。
 */
export function sanitizeMultilineTail(
  raw: string,
  maxLines = 12,
  maxChars = 2048,
): { lines: string[]; clipped: boolean } {
  const withoutAnsi = stripAnsi(raw);
  const rawLines = withoutAnsi
    .split(/\r\n|\r|\n/)
    .map((line) =>
      line
        .replace(BIDI_AND_ZERO_WIDTH_RE, '')
        .replace(CONTROL_CHAR_RE, ' ')
        .replace(/\s+$/g, ''),
    );

  // 裁剪首尾空白行, 保留中间段落结构
  let start = 0;
  let end = rawLines.length;
  while (start < end && rawLines[start]!.trim() === '') start += 1;
  while (end > start && rawLines[end - 1]!.trim() === '') end -= 1;
  const meaningful = rawLines.slice(start, end);
  if (meaningful.length === 0) return { lines: [], clipped: false };

  let clipped = meaningful.length > maxLines;
  const tail = meaningful.slice(-maxLines);

  // 从末尾向前按总字符预算截取, 保证最关键的最终报错行始终完整保留
  const kept: string[] = [];
  let chars = 0;
  for (let i = tail.length - 1; i >= 0; i -= 1) {
    const line = tail[i]!;
    const nextChars = chars + line.length + (kept.length > 0 ? 1 : 0);
    if (nextChars > maxChars && kept.length > 0) {
      clipped = true;
      break;
    }
    const safeLine =
      line.length > maxChars ? `…${line.slice(-(maxChars - 1))}` : line;
    if (safeLine !== line) clipped = true;
    kept.push(safeLine);
    chars += safeLine.length + (kept.length > 1 ? 1 : 0);
  }
  kept.reverse();
  return { lines: kept, clipped };
}

/** 从 registry URL 提取紧凑主机名供进度条展示 (解析失败返回空串) */
export function extractRegistryHost(registry: string): string {
  try {
    return new URL(registry).host;
  } catch {
    return '';
  }
}

const KV_LABEL_COLS = 10;

/** 统一自更新渲染器 (受控标准 SGR, 全部外部文本强制经 sanitizeText 净化, 全文左对齐) */
export interface UpdateUi {
  /** 顶栏: ▍ <BIN>   自更新 */
  header(binName: string): string;
  /** 键值信息行: `<压暗标签>  <内容>` */
  kv(
    label: string,
    value: string,
    tone?: 'plain' | 'bold' | 'cyan' | 'dim',
  ): string;
  /** 正文行 */
  body(text: string): string;
  /** 柔和提示行 (压暗) */
  hint(text: string): string;
  /** 黄色警示行 */
  warn(text: string): string;
  /** 绿色成功确认行 (行尾绿色 ✓) */
  success(text: string, suffix?: string): string;
  /** 发现新版本行 (高亮目标版本号) */
  foundUpdate(fromVer: string, toVer: string, registry: string): string;
  /** 错误首行 (stderr 着色时带红色 ✗ 前缀) */
  error(text: string): string;
  /** 错误补充行 */
  errorHint(text: string): string;
  /** 失败时展示的捕获日志单行 (`│ <line>`) */
  errorLogLine(line: string): string;
}

/** 创建绑定双通道着色开关与界面语言的自更新渲染器 */
export function createUpdateUi(
  color: ColorChannels,
  locale: Locale = 'zh',
): UpdateUi {
  const out = color.stdout;
  const err = color.stderr;
  const labelCols = locale === 'en' ? 15 : KV_LABEL_COLS;

  return {
    header(binName: string): string {
      const badgeText = `${BAR_BLOCK} ${sanitizeText(binName).toUpperCase()} `;
      return `${paint(badgeText, '1;7', out)}  ${paint(t(locale, '自更新', 'Self-Update'), '1', out)}`;
    },
    kv(label: string, value: string, tone = 'plain'): string {
      const safeLabel = sanitizeText(label);
      const safeValue = sanitizeText(value);
      const pad = ' '.repeat(Math.max(2, labelCols - displayWidth(safeLabel)));
      let styledValue = safeValue;
      if (tone === 'bold') styledValue = paint(safeValue, '1', out);
      else if (tone === 'cyan') styledValue = paint(safeValue, '36', out);
      else if (tone === 'dim') styledValue = paint(safeValue, '2', out);
      return `${paint(safeLabel, '2', out)}${pad}${styledValue}`;
    },
    body(text: string): string {
      return sanitizeText(text);
    },
    hint(text: string): string {
      return paint(sanitizeText(text), '2', out);
    },
    warn(text: string): string {
      return paint(sanitizeText(text), '33', out);
    },
    success(text: string, suffix?: string): string {
      const tail =
        suffix !== undefined && suffix !== ''
          ? ` ${paint(sanitizeText(suffix), '2', out)}`
          : '';
      return `${sanitizeText(text)}${tail} ${paint('✓', '1;32', out)}`;
    },
    foundUpdate(fromVer: string, toVer: string, registry: string): string {
      const safeFrom = sanitizeText(fromVer);
      const safeTo = sanitizeText(toVer);
      const safeReg = sanitizeText(registry);
      const arrow = paint('→', '2', out);
      const target = paint(`v${safeTo}`, '1;36', out);
      if (locale === 'en') {
        const src = paint(`(${safeReg})`, '2', out);
        return `Update available: v${safeFrom} ${arrow} ${target} ${src}`;
      }
      const src = paint(`(源: ${safeReg})`, '2', out);
      return `发现新版本: v${safeFrom} ${arrow} ${target} ${src}`;
    },
    error(text: string): string {
      const safe = sanitizeText(text);
      return err ? `${paint('✗', '1;31', true)} ${safe}` : safe;
    },
    errorHint(text: string): string {
      const safe = sanitizeText(text);
      return paint(safe, '2', err);
    },
    errorLogLine(line: string): string {
      const bar = paint('│', '2', err);
      return `${bar} ${line}`;
    },
  };
}
