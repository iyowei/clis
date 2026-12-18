/**
 * 分辨率预设解析、内置主题表、颜色校验与居中浮窗几何计算 (纯确定性无副作用)。
 */
import { ReelError, loc } from './errors.ts';
import type {
  BuiltinThemeInfo,
  ReelFormat,
  ReelLocale,
  ResolutionPreset,
  ResolutionSpec,
  ResolvedLayout,
  RgbColor,
  WindowChrome,
} from './types.ts';

export const RESOLUTION_PRESETS: Readonly<
  Record<ResolutionPreset, ResolutionSpec>
> = {
  '720p': { label: '720p', width: 1280, height: 720 },
  '1080p': { label: '1080p', width: 1920, height: 1080 },
  '1440p': { label: '1440p', width: 2560, height: 1440 },
  '4k': { label: '4k', width: 3840, height: 2160 },
};

export const BUILTIN_THEMES: readonly BuiltinThemeInfo[] = [
  {
    name: 'TokyoNight',
    vhsTheme: 'TokyoNight',
    windowBg: '#16161e',
    backdropBg: '#0f111a',
  },
  {
    name: 'Catppuccin Mocha',
    vhsTheme: 'Catppuccin Mocha',
    windowBg: '#1e1e2e',
    backdropBg: '#11111b',
  },
  {
    name: 'Dracula',
    vhsTheme: 'Dracula',
    windowBg: '#282a36',
    backdropBg: '#191a21',
  },
  {
    name: 'OneDark',
    vhsTheme: 'OneDark',
    windowBg: '#282c34',
    backdropBg: '#1b1e24',
  },
  {
    name: 'Nord',
    vhsTheme: 'Nord',
    windowBg: '#2e3440',
    backdropBg: '#1f242d',
  },
  {
    name: 'GitHub Dark',
    vhsTheme: 'GitHub Dark',
    windowBg: '#0d1117',
    backdropBg: '#06090e',
  },
  {
    name: 'GruvboxDark',
    vhsTheme: 'GruvboxDark',
    windowBg: '#282828',
    backdropBg: '#1b1b1b',
  },
];

export const DEFAULT_THEME = 'TokyoNight';
export const DEFAULT_BACKDROP = '#0f111a';
export const DEFAULT_FONT_FAMILY = 'Hack Nerd Font Mono';
export const DEFAULT_FPS = 30;
export const DEFAULT_CRF = 14;

const HEX_COLOR_RE = /^#([0-9a-fA-F]{6})$/;
const CUSTOM_RES_RE = /^(\d{3,4})[xX](\d{3,4})$/;

const MIN_DIM = 320;
const MAX_DIM = 7680;

export function findBuiltinTheme(name: string): BuiltinThemeInfo | undefined {
  const norm = name.trim().toLowerCase();
  return BUILTIN_THEMES.find(
    (item) =>
      item.name.toLowerCase() === norm || item.vhsTheme.toLowerCase() === norm,
  );
}

export function parseHexColor(
  raw: string,
  locale?: ReelLocale,
): { readonly hex: string; readonly rgb: RgbColor } {
  const trimmed = raw.trim();
  const m = HEX_COLOR_RE.exec(trimmed);
  if (!m) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `非法颜色值 "${raw}": 须为 6 位十六进制颜色 (如 #0f111a)`,
        `Invalid color "${raw}": expected 6-digit hex color (e.g. #0f111a)`,
      ),
    );
  }
  const digits = m[1]!.toLowerCase();
  return {
    hex: `#${digits}`,
    rgb: {
      r: Number.parseInt(digits.slice(0, 2), 16),
      g: Number.parseInt(digits.slice(2, 4), 16),
      b: Number.parseInt(digits.slice(4, 6), 16),
    },
  };
}

export function parseResolution(
  raw: string | undefined,
  locale?: ReelLocale,
): ResolutionSpec {
  const value = (raw ?? '1080p').trim().toLowerCase();
  if (value in RESOLUTION_PRESETS) {
    return RESOLUTION_PRESETS[value as ResolutionPreset];
  }
  const m = CUSTOM_RES_RE.exec(value);
  if (!m) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `非法分辨率 "${raw ?? ''}": 支持 720p / 1080p / 1440p / 4k 或 WxH (如 1920x1080)`,
        `Invalid resolution "${raw ?? ''}": expected 720p, 1080p, 1440p, 4k, or WxH (e.g. 1920x1080)`,
      ),
    );
  }
  const width = Number.parseInt(m[1]!, 10);
  const height = Number.parseInt(m[2]!, 10);
  if (
    width < MIN_DIM ||
    height < MIN_DIM ||
    width > MAX_DIM ||
    height > MAX_DIM
  ) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `分辨率 ${width}x${height} 超出范围 (${MIN_DIM}..${MAX_DIM})`,
        `Resolution ${width}x${height} is out of range (${MIN_DIM}..${MAX_DIM})`,
      ),
    );
  }
  if (width % 2 !== 0 || height % 2 !== 0) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `分辨率 ${width}x${height} 的宽高必须均为偶数 (H.264 yuv420p 编码要求)`,
        `Resolution ${width}x${height} must have even width and height (required by H.264 yuv420p)`,
      ),
    );
  }
  return { label: `${width}x${height}`, width, height };
}

export function validateFps(
  raw: number | undefined,
  locale?: ReelLocale,
): number {
  const fps = raw ?? DEFAULT_FPS;
  if (!Number.isInteger(fps) || fps < 10 || fps > 60) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `非法帧率 ${String(fps)}: 须为 10 到 60 之间的整数`,
        `Invalid fps ${String(fps)}: expected an integer between 10 and 60`,
      ),
    );
  }
  return fps;
}

export function validateCrf(
  raw: number | undefined,
  locale?: ReelLocale,
): number {
  const crf = raw ?? DEFAULT_CRF;
  if (!Number.isInteger(crf) || crf < 0 || crf > 35) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `非法 CRF 质量值 ${String(crf)}: 须为 0 到 35 之间的整数 (推荐 14)`,
        `Invalid CRF ${String(crf)}: expected an integer between 0 and 35 (recommended 14)`,
      ),
    );
  }
  return crf;
}

export function detectOutputFormat(
  outputPath: string,
  locale?: ReelLocale,
): ReelFormat {
  const lower = outputPath.trim().toLowerCase();
  if (lower.endsWith('.mp4')) return 'mp4';
  if (lower.endsWith('.webm')) return 'webm';
  if (lower.endsWith('.gif')) return 'gif';
  throw new ReelError(
    'INVALID_ARGUMENT',
    loc(
      locale,
      `不支持的输出格式 "${outputPath}": 仅支持 .mp4 / .webm / .gif`,
      `Unsupported output format "${outputPath}": expected .mp4, .webm, or .gif`,
    ),
  );
}

function roundEven(value: number): number {
  const rounded = Math.round(value);
  return rounded % 2 === 0 ? rounded : rounded - 1;
}

/**
 * 基于目标画布分辨率与外框模式计算像素级黄金浮窗布局:
 * 1080p macOS 浮窗精确对齐 1600x980 居中 (左右 160px / 上下 50px, 33px 字体, 54px 标题栏与内边距)。
 */
export function computeLayout(opts: {
  readonly width: number;
  readonly height: number;
  readonly chrome: WindowChrome;
  readonly shadow: boolean;
  readonly fontSize?: number;
  readonly locale?: ReelLocale;
}): ResolvedLayout {
  const { width, height, chrome, shadow, locale } = opts;
  const scale = Math.min(width / 1920, height / 1080);

  if (opts.fontSize !== undefined) {
    if (
      !Number.isInteger(opts.fontSize) ||
      opts.fontSize < 10 ||
      opts.fontSize > 120
    ) {
      throw new ReelError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          `非法字号 ${String(opts.fontSize)}: 须为 10 到 120 之间的整数`,
          `Invalid font size ${String(opts.fontSize)}: expected an integer between 10 and 120`,
        ),
      );
    }
  }

  const autoFontSize = Math.max(12, Math.round(33 * scale));
  const fontSize = opts.fontSize ?? autoFontSize;

  if (chrome === 'none') {
    const padding = Math.max(16, roundEven(48 * scale));
    return {
      canvasWidth: width,
      canvasHeight: height,
      winWidth: width,
      winHeight: height,
      winLeft: 0,
      winTop: 0,
      padding,
      barHeight: 0,
      borderRadius: 0,
      contentLeft: padding,
      contentTop: padding,
      contentWidth: width - padding * 2,
      contentHeight: height - padding * 2,
      fontSize,
      chrome,
      shadow: false,
    };
  }

  const winWidth = Math.max(240, roundEven(width * (1600 / 1920)));
  const winHeight = Math.max(200, roundEven(height * (980 / 1080)));
  const winLeft = Math.floor((width - winWidth) / 2);
  const winTop = Math.floor((height - winHeight) / 2);
  const padding = Math.max(16, roundEven(54 * scale));
  const barHeight = Math.max(24, roundEven(54 * scale));
  const borderRadius = Math.max(8, Math.round(20 * scale));
  const contentWidth = winWidth - padding * 2;
  const contentHeight = winHeight - padding * 2 - barHeight;

  if (contentWidth < 120 || contentHeight < 100) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `画布分辨率 ${width}x${height} 过小, 无法容纳居中浮窗内容区`,
        `Canvas ${width}x${height} is too small to fit the centered window content area`,
      ),
    );
  }

  return {
    canvasWidth: width,
    canvasHeight: height,
    winWidth,
    winHeight,
    winLeft,
    winTop,
    padding,
    barHeight,
    borderRadius,
    contentLeft: winLeft + padding,
    contentTop: winTop + barHeight + padding,
    contentWidth,
    contentHeight,
    fontSize,
    chrome,
    shadow,
  };
}
