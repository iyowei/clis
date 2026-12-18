/**
 * `@iyowei/fan-cli` 终端原子样式、列宽度量、渐变进度块与 `--watch` 底栏/单行降级渲染原语。
 */
import { type Locale, sanitizeCliText, t } from '@iyowei/cli-i18n';
import {
  displayWidth,
  padEndDisplay,
  paintSgr as paint,
} from '@iyowei/cli-tty';
import {
  type FanPersistedState,
  type FanStatusReport,
  type FanWarning,
  formatTempValue,
  resolveBoostFullTempC,
  resolveBoostTempC,
} from '@iyowei/fan';

export { displayWidth, padEndDisplay, paint };

export const BAR_BLOCK = '▍';
export const NEUTRAL_BLOCK = '░';
const BANNER = 'FAN';
export const PANEL_WIDTH_ZH = 64;
export const PANEL_WIDTH_EN = 67;
const GAUGE_FILLED_CHAR = '◼';
const GAUGE_EMPTY_CHAR = '▪';

type Rgb = readonly [number, number, number];

const GRADIENT_STOPS: readonly (readonly [number, Rgb])[] = [
  [0.0, [52, 211, 153]],
  [0.45, [56, 189, 248]],
  [0.78, [251, 191, 36]],
  [1.0, [251, 113, 133]],
];
const EMPTY_CELL_RGB: Rgb = [68, 75, 89];

function paintRgb(text: string, [r, g, b]: Rgb, color: boolean): string {
  return color
    ? `\u001B[38;2;${String(r)};${String(g)};${String(b)}m${text}\u001B[0m`
    : text;
}

function interpolateGaugeColor(ratio: number): Rgb {
  const clamped = Math.max(0, Math.min(1, ratio));
  for (let i = 0; i < GRADIENT_STOPS.length - 1; i += 1) {
    const [t0, c0] = GRADIENT_STOPS[i]!;
    const [t1, c1] = GRADIENT_STOPS[i + 1]!;
    if (clamped <= t1) {
      const local = t1 === t0 ? 0 : (clamped - t0) / (t1 - t0);
      return [
        Math.round(c0[0] + (c1[0] - c0[0]) * local),
        Math.round(c0[1] + (c1[1] - c0[1]) * local),
        Math.round(c0[2] + (c1[2] - c0[2]) * local),
      ];
    }
  }
  return GRADIENT_STOPS[GRADIENT_STOPS.length - 1]![1];
}

/** 渲染顶部品牌胶囊页眉 (以负空间留白代替横贯分割线, 右端与风扇范围列严格对齐) */
export function headerLines(
  title: string,
  rightTag: string,
  color: boolean,
  locale: Locale = 'zh',
  rightTagStyled?: string,
): string[] {
  const panelWidth = locale === 'en' ? PANEL_WIDTH_EN : PANEL_WIDTH_ZH;
  const badgePlain = `${BAR_BLOCK} ${BANNER} `;
  const leftPlain = `${badgePlain}  ${title}`;
  const gap = Math.max(
    2,
    panelWidth - displayWidth(leftPlain) - displayWidth(rightTag),
  );
  const renderedRight = rightTagStyled ?? paint(rightTag, '2', color);
  const head = `  ${paint(badgePlain, '1;7', color)}  ${paint(title, '1', color)}${' '.repeat(gap)}${renderedRight}`;
  return [head, ''];
}

/** 构造页眉右侧芯片温区与硬件来源标签 (按 <65°C 绿 / 65-82°C 黄 / >=82°C 红分级着色) */
export function formatHeaderTempTag(
  hotspotTempC: number | undefined,
  color: boolean,
  locale: Locale = 'zh',
): { plain: string; styled: string } {
  if (typeof hotspotTempC !== 'number' || !Number.isFinite(hotspotTempC)) {
    return { plain: 'AppleSMC', styled: paint('AppleSMC', '2', color) };
  }
  const tempStr = `${hotspotTempC.toFixed(1)}°C`;
  const prefix = locale === 'en' ? 'SoC ' : '核心 ';
  const suffix = ' · AppleSMC';
  let tempSgr = '32';
  if (hotspotTempC >= 82) {
    tempSgr = '1;31';
  } else if (hotspotTempC >= 65) {
    tempSgr = '33';
  }
  return {
    plain: `${prefix}${tempStr}${suffix}`,
    styled: `${paint(prefix, '2', color)}${paint(tempStr, tempSgr, color)}${paint(suffix, '2', color)}`,
  };
}

export function neutralLine(text: string, color: boolean): string {
  return `  ${paint(`${NEUTRAL_BLOCK} ${text}`, '2', color)}`;
}

export function okNoteLine(text: string, color: boolean): string {
  return `  ${paint('✓', '32', color)} ${paint(text, '2', color)}`;
}

export function warnNoteLine(text: string, color: boolean): string {
  return `  ${paint('!', '33', color)} ${paint(text, '33', color)}`;
}

export function hintNoteLine(text: string, color: boolean): string {
  return `    ${paint('→', '2', color)} ${paint(text, '2', color)}`;
}

export function renderGaugeBar(
  percent: number,
  cells: number,
  color: boolean,
  spinning = false,
): string {
  const clamped = Math.max(0, Math.min(100, percent));
  let filled = Math.round((clamped / 100) * cells);
  if (spinning && filled === 0 && cells > 0) {
    filled = 1;
  }
  const empty = Math.max(0, cells - filled);
  const denom = Math.max(1, cells - 1);
  const parts: string[] = [];
  for (let i = 0; i < filled; i += 1) {
    parts.push(
      paintRgb(GAUGE_FILLED_CHAR, interpolateGaugeColor(i / denom), color),
    );
  }
  if (empty > 0) {
    parts.push(paintRgb(GAUGE_EMPTY_CHAR.repeat(empty), EMPTY_CELL_RGB, color));
  }
  return parts.join('');
}

function classifyPersistedStrategy(
  state: FanPersistedState | null | undefined,
): { hasAuto: boolean; hasFloor: boolean; hasExplicitFixed: boolean } {
  if (state === null || state === undefined) {
    return { hasAuto: false, hasFloor: false, hasExplicitFixed: false };
  }
  let hasAuto = false;
  let hasFloor = false;
  let hasExplicitFixed = false;
  for (const entry of Object.values(state.fans)) {
    if (entry.mode === 'auto') {
      hasAuto = true;
      continue;
    }
    const isMax = entry.kind === 'percent' && entry.value >= 100;
    if (isMax) continue;
    if (entry.strategy === 'fixed') {
      hasExplicitFixed = true;
    } else {
      hasFloor = true;
    }
  }
  return { hasAuto, hasFloor, hasExplicitFixed };
}

/** 渲染持久化调速策略补充提示行 (保底下限/自动积极散热、混合策略或 `--fixed` 锁定转速) */
export function renderStrategyNoteLine(
  state: FanPersistedState | null | undefined,
  locale: Locale,
  color: boolean,
): string | null {
  const { hasAuto, hasFloor, hasExplicitFixed } =
    classifyPersistedStrategy(state);
  const boostStr = formatTempValue(resolveBoostTempC(state));
  const fullStr = formatTempValue(resolveBoostFullTempC(state));
  if ((hasFloor || hasAuto) && hasExplicitFixed) {
    return okNoteLine(
      t(
        locale,
        `混合策略 · 自动/保底风扇 ${boostStr}°C->${fullStr}°C 线性提速, --fixed 维持定速`,
        `Mixed mode · Auto/floor fans ramp ${boostStr}°C..${fullStr}°C, --fixed constant`,
      ),
      color,
    );
  }
  if (hasFloor) {
    return okNoteLine(
      t(
        locale,
        `保底下限模式 · 温度升高线性提速 (${boostStr}°C->${fullStr}°C, fan boost 可调)`,
        `Floor mode · Linear ramp ${boostStr}°C..${fullStr}°C (fan boost tunes)`,
      ),
      color,
    );
  }
  if (hasAuto) {
    return okNoteLine(
      t(
        locale,
        `自动风扇 ${boostStr}°C->${fullStr}°C 积极散热 (满速风扇维持 100%)`,
        `Auto fans boost ${boostStr}°C..${fullStr}°C (max fans stay 100%)`,
      ),
      color,
    );
  }
  if (hasExplicitFixed) {
    return neutralLine(
      t(
        locale,
        '固定转速模式 (--fixed) · 恒定维持目标转速',
        'Fixed speed mode (--fixed) · Constant target RPM',
      ),
      color,
    );
  }
  return null;
}

/** 为 `status` / `apply` / `boost` 的已存预设摘要附加策略与积极散热曲线后缀 */
export function appendSavedStrategyTag(
  summary: string,
  state: FanPersistedState | null | undefined,
  locale: Locale,
): string {
  const { hasAuto, hasFloor, hasExplicitFixed } =
    classifyPersistedStrategy(state);
  const boostStr = formatTempValue(resolveBoostTempC(state));
  const fullStr = formatTempValue(resolveBoostFullTempC(state));
  if (isAllAutoPersisted(state)) {
    return t(
      locale,
      `${summary} · ${boostStr}°C->${fullStr}°C 积极散热`,
      `${summary} · Boost ${boostStr}°C..${fullStr}°C`,
    );
  }
  if (hasFloor && !hasExplicitFixed) {
    return t(
      locale,
      `${summary} · 保底下限 (${boostStr}°C->${fullStr}°C 提速)`,
      `${summary} · Floor (boost ${boostStr}°C..${fullStr}°C)`,
    );
  }
  if (hasExplicitFixed && !hasFloor && !hasAuto) {
    return t(locale, `${summary} · 固定转速`, `${summary} · Fixed`);
  }
  if (hasFloor || hasAuto) {
    return t(
      locale,
      `${summary} · ${boostStr}°C->${fullStr}°C 积极散热`,
      `${summary} · Boost ${boostStr}°C..${fullStr}°C`,
    );
  }
  return summary;
}

export function renderWarningLines(
  warning: FanWarning,
  locale: Locale,
  color: boolean,
): string[] {
  if (warning.code === 'DAEMON_SYNC_FAILED') {
    const detail =
      warning.detail !== undefined && warning.detail !== ''
        ? sanitizeCliText(warning.detail)
        : undefined;
    const head =
      detail !== undefined
        ? t(
            locale,
            `后台守护暂未完成同步 · ${detail}`,
            `Background daemon sync skipped · ${detail}`,
          )
        : sanitizeCliText(warning.message);
    return [
      warnNoteLine(head, color),
      hintNoteLine(
        t(
          locale,
          '运行 fan persist sync 重新同步',
          "Run 'fan persist sync' to retry",
        ),
        color,
      ),
    ];
  }
  return [warnNoteLine(formatWarningMessage(warning, locale), color)];
}

export function formatWarningMessage(
  warning: FanWarning,
  locale: Locale,
): string {
  const cleanMessage = sanitizeCliText(warning.message);
  if (
    warning.code === 'STATE_CORRUPT' &&
    locale === 'en' &&
    !cleanMessage.startsWith('Persisted state')
  ) {
    return `Persisted state file is corrupted or unreadable (${cleanMessage})`;
  }
  return cleanMessage;
}

function formatSingleEntry(
  entry: FanPersistedState['fans'][string],
  locale: Locale,
): string {
  if (entry.mode === 'auto') return t(locale, '自动', 'Auto');
  return entry.kind === 'percent'
    ? `${String(entry.value)}%`
    : `${String(Math.round(entry.value))} RPM`;
}

export function formatPersistedSummary(
  state: FanPersistedState | null | undefined,
  locale: Locale = 'zh',
): string | null {
  if (state === null || state === undefined) return null;
  const entries = Object.entries(state.fans).sort(([a], [b]) =>
    a.localeCompare(b, 'en', { numeric: true }),
  );
  if (entries.length === 0) return null;
  const labels = entries.map(([, entry]) => formatSingleEntry(entry, locale));
  const allSame = labels.every((lbl) => lbl === labels[0]);
  if (allSame) {
    const autoToken = t(locale, '自动', 'Auto');
    return labels[0] === autoToken
      ? t(locale, '系统自动温控', 'Auto Thermal')
      : labels[0]!;
  }
  return entries
    .map(([idx, entry]) => `Fan ${idx}: ${formatSingleEntry(entry, locale)}`)
    .join(' · ');
}

export function isAllAutoPersisted(
  state: FanPersistedState | null | undefined,
): boolean {
  if (state === null || state === undefined) return false;
  const values = Object.values(state.fans);
  return values.length > 0 && values.every((v) => v.mode === 'auto');
}

function formatWatchInterval(intervalSec: number): string {
  const rounded = Math.round(intervalSec * 1000) / 1000;
  return `${String(rounded)}s`;
}

/** 构造 `--watch` 交互 TTY 原地刷新仪表盘底栏 */
export function formatWatchFooterLine(options: {
  timestamp: string;
  intervalSec: number;
  color: boolean;
  locale: Locale;
}): string {
  const dot = paint('●', '32', options.color);
  const label =
    options.locale === 'en' ? padEndDisplay('Live Watch', 14) : '实时监控  ';
  const intervalStr = formatWatchInterval(options.intervalSec);
  const detail = t(
    options.locale,
    `${options.timestamp} · 每 ${intervalStr} 刷新 (Ctrl+C 退出)`,
    `${options.timestamp} · Every ${intervalStr} (Ctrl+C to stop)`,
  );
  return `  ${dot} ${paint(`${label}${detail}`, '2', options.color)}`;
}

/** 渲染 `--watch` 非 TTY / 流式降级单行实时采样输出 */
export function renderWatchLine(
  report: FanStatusReport,
  timestamp: string,
  color: boolean,
  locale: Locale = 'zh',
): string {
  const parts = report.fans.map((f) => {
    const rpmNum = Math.round(f.actualRpm);
    const rpm = `${String(rpmNum).padStart(4)} RPM`;
    const bar = renderGaugeBar(f.percent, 8, color, rpmNum > 0);
    const pct = `${String(Math.round(f.percent)).padStart(3)}%`;
    const tag =
      f.mode === 'manual'
        ? paint(
            `${t(locale, '手动', 'Manual')} ${String(Math.round(f.targetRpm))}`,
            '36',
            color,
          )
        : paint(t(locale, '自动', 'Auto'), '32', color);
    return `${paint(`F${String(f.index)}`, '1', color)} ${rpm} ${bar} ${pct} (${tag})`;
  });
  const ts = paint(timestamp, '2', color);
  const tempSuffix =
    typeof report.hotspotTempC === 'number' &&
    Number.isFinite(report.hotspotTempC)
      ? `   ·   ${paint(`${String(Math.round(report.hotspotTempC))}°C`, '2', color)}`
      : '';
  return `  ${ts}   ${parts.join('   ·   ')}${tempSuffix}`;
}
