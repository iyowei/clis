/**
 * `@iyowei/fan-cli` 终端仪表渲染构件 (纯函数, 零 IO, 支持中英双语 Apple HIG 精确等宽栅格):
 * - 中文栅格: 64 列面板 (`total = 66` 列, 状态列 `13` 列);
 * - 英文栅格: 67 列面板 (`total = 69` 列, 状态列 `16` 列, `Starting` 与 `2818 RPM` 同为 8 列零跳动);
 * - `color=false` 时零 ANSI 且与着色版逐字等价。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import {
  DEFAULT_BOOST_FULL_TEMP_C,
  DEFAULT_BOOST_TEMP_C,
  type FanInfo,
  type FanStatusReport,
  computePercent,
  formatTempValue,
  resolveBoostFullTempC,
  resolveBoostTempC,
} from '@iyowei/fan';

import {
  type BoostMutationAction,
  buildBoostFooterLines,
  renderBoostStatus,
} from './render-boost.ts';
import { renderPersistStatus } from './render-persist.ts';
import {
  BAR_BLOCK,
  NEUTRAL_BLOCK,
  appendSavedStrategyTag,
  displayWidth,
  formatHeaderTempTag,
  formatPersistedSummary,
  formatWatchFooterLine,
  headerLines,
  isAllAutoPersisted,
  neutralLine,
  okNoteLine,
  padEndDisplay,
  paint,
  renderGaugeBar,
  renderStrategyNoteLine,
  renderWarningLines,
  renderWatchLine,
} from './render-primitives.ts';

export {
  BAR_BLOCK,
  NEUTRAL_BLOCK,
  displayWidth,
  formatHeaderTempTag,
  formatPersistedSummary,
  headerLines,
  neutralLine,
  paint,
  renderBoostStatus,
  renderPersistStatus,
  renderWatchLine,
};

const GAUGE_CELLS = 12;
const MODE_COL_WIDTH_ZH = 13;
const MODE_COL_WIDTH_EN = 16;
/** 手动模式稳态展示容差 (RPM): 在 <= 35 RPM 传感器正常微波动内显示「手动 / Manual」 */
export const SETTLE_TOLERANCE_RPM = 35;

function rawPercentTenths(fan: FanInfo): number {
  const span = fan.maxRpm - fan.minRpm;
  if (span <= 0) return 0;
  return Math.round(((fan.actualRpm - fan.minRpm) / span) * 1000);
}

/**
 * 通用手动到位判定 (零硬编码特定档位分支):
 * 先拦截 `targetRpm > 0` 但 `Math.round(actualRpm) === 0` 的静止起转态, 再要求展示百分比十分位
 * (`Math.round(fan.percent * 10)`) 严格等于目标十分位 (`targetTenths`); 在 `0.0%` (`minRpm`) 处
 * 额外校验实际转速距目标转速不超过 `SETTLE_TOLERANCE_RPM` (`35 RPM`), 防止低速下限夹逼误判到位。
 * 无论升速 (`35.9% -> 36.0%`、`89.9% -> 90.0%`、`99.7% -> 100.0%`) 还是降速 (`36.1% -> 36.0%`),
 * 均须所有受控风扇精确收敛后才退出。
 */
export function isManualFanSettled(fan: FanInfo): boolean {
  if (fan.maxRpm <= fan.minRpm) return true;
  if (fan.targetRpm > 0 && Math.round(fan.actualRpm) === 0) return false;
  const targetTenths = Math.round(
    computePercent(fan.targetRpm, fan.minRpm, fan.maxRpm) * 10,
  );
  const actualTenths = Math.round(fan.percent * 10);
  if (actualTenths !== targetTenths) {
    return false;
  }
  return targetTenths === 0
    ? Math.abs(fan.actualRpm - fan.targetRpm) <= SETTLE_TOLERANCE_RPM
    : true;
}

function manualModeLabel(
  fan: FanInfo,
  locale: Locale,
  settling = false,
): { text: string; sgr: string } {
  const rpmNum = Math.round(fan.actualRpm);
  const targetStr = `${String(Math.round(fan.targetRpm)).padStart(4)} RPM`;
  const targetTenths = Math.round(
    computePercent(fan.targetRpm, fan.minRpm, fan.maxRpm) * 10,
  );
  const rawTenths = rawPercentTenths(fan);
  const settled = isManualFanSettled(fan);
  const diff = fan.targetRpm - fan.actualRpm;
  const isRamping =
    !settled &&
    (settling ? rawTenths < targetTenths : diff > SETTLE_TOLERANCE_RPM);
  const isSlowing =
    !settled &&
    (settling ? rawTenths > targetTenths : diff < -SETTLE_TOLERANCE_RPM);

  if (locale === 'en') {
    // 4 类英文标签统一精确对齐 16 列 (`Target  ` / `Ramping ` / `Slowing ` / `Manual  ` + `XXXX RPM`)
    if (rpmNum === 0 && fan.targetRpm > 0) {
      return { text: `Target  ${targetStr}`, sgr: '33' };
    }
    if (isRamping) {
      return { text: `Ramping ${targetStr}`, sgr: '33' };
    }
    if (isSlowing) {
      return { text: `Slowing ${targetStr}`, sgr: '36' };
    }
    return { text: `Manual  ${targetStr}`, sgr: '36' };
  }
  if (rpmNum === 0 && fan.targetRpm > 0) {
    return { text: `目标 ${targetStr}`, sgr: '33' };
  }
  if (isRamping) {
    return { text: `提速 ${targetStr}`, sgr: '33' };
  }
  if (isSlowing) {
    return { text: `降速 ${targetStr}`, sgr: '36' };
  }
  return { text: `手动 ${targetStr}`, sgr: '36' };
}

function formatActualRpm(fan: FanInfo, color: boolean, locale: Locale): string {
  const rpmNum = Math.round(fan.actualRpm);
  if (rpmNum === 0 && fan.mode === 'manual' && fan.targetRpm > 0) {
    return locale === 'en'
      ? paint('Starting', '33', color)
      : `  ${paint('起转中', '33', color)}`;
  }
  if (rpmNum === 0) {
    return paint('   0 RPM', '2', color);
  }
  return `${paint(String(rpmNum).padStart(4), '1', color)}${paint(' RPM', '2', color)}`;
}

function formatFanLine(
  fan: FanInfo,
  color: boolean,
  settlingAuto = false,
  locale: Locale = 'zh',
): string {
  const modeColWidth = locale === 'en' ? MODE_COL_WIDTH_EN : MODE_COL_WIDTH_ZH;
  const label = paint(`Fan ${String(fan.index)}`, '1', color);
  const rpmNum = Math.round(fan.actualRpm);
  const actual = formatActualRpm(fan, color, locale);

  const bar = renderGaugeBar(fan.percent, GAUGE_CELLS, color, rpmNum > 0);
  const pctRaw = `${fan.percent.toFixed(1).padStart(5)}%`;
  const pct = rpmNum === 0 ? paint(pctRaw, '2', color) : pctRaw;

  let modeStyled: string;
  if (fan.mode === 'manual') {
    const { text: plain, sgr } = manualModeLabel(fan, locale, settlingAuto);
    const pad = ' '.repeat(Math.max(0, modeColWidth - displayWidth(plain)));
    modeStyled = `${paint(plain, sgr, color)}${pad}`;
  } else {
    const decelerating = settlingAuto && rpmNum > 0;
    const plain = decelerating
      ? t(locale, '自动 (降速中)', 'Spinning down')
      : t(locale, '自动温控', 'Auto Thermal');
    const pad = ' '.repeat(Math.max(0, modeColWidth - displayWidth(plain)));
    modeStyled = `${paint(plain, decelerating ? '33' : '32', color)}${pad}`;
  }

  const rangeRaw =
    `${String(Math.round(fan.minRpm))}-${String(Math.round(fan.maxRpm))}`.padStart(
      9,
    );
  const range = paint(rangeRaw, '2', color);

  return `  ${label}  ${actual}  ${bar} ${pct}   ${modeStyled}   ${range}`;
}

/** 渲染完整状态或控制结果 (人类可读仪表盘或 JSON) */
export function renderReport(
  report: FanStatusReport,
  options: {
    color: boolean;
    json: boolean;
    title?: string;
    extraHint?: string;
    extraHintPrestyled?: boolean;
    extraFooterLine?: string;
    settlingAuto?: boolean;
    boostAction?: BoostMutationAction;
    locale?: Locale;
  },
): string {
  if (options.json) {
    return JSON.stringify(report, null, 2);
  }
  const locale = options.locale ?? 'zh';
  const defaultTitle = t(locale, '风扇状态', 'Fan Status');
  const rightTag = formatHeaderTempTag(
    report.hotspotTempC,
    options.color,
    locale,
  );
  const lines: string[] = [
    '',
    ...headerLines(
      options.title ?? defaultTitle,
      rightTag.plain,
      options.color,
      locale,
      rightTag.styled,
    ),
  ];
  for (const fan of report.fans) {
    lines.push(
      formatFanLine(fan, options.color, options.settlingAuto === true, locale),
    );
  }

  const footers: string[] = [];
  if (options.boostAction !== undefined && report.didPersist === true) {
    footers.push(
      ...buildBoostFooterLines({
        persisted: report.persisted,
        action: options.boostAction,
        locale,
        color: options.color,
      }),
    );
  } else if (report.didPersist === true) {
    const summary = formatPersistedSummary(report.persisted, locale);
    if (isAllAutoPersisted(report.persisted)) {
      const boostStr = formatTempValue(resolveBoostTempC(report.persisted));
      const fullStr = formatTempValue(resolveBoostFullTempC(report.persisted));
      footers.push(
        okNoteLine(
          t(
            locale,
            `已保存为系统自动温控 · ${boostStr}°C->${fullStr}°C 积极散热 (fan boost 可调)`,
            `Saved as auto thermal · Boost ${boostStr}°C..${fullStr}°C (fan boost tunes)`,
          ),
          options.color,
        ),
      );
    } else {
      footers.push(
        okNoteLine(
          summary !== null
            ? t(
                locale,
                `已记住预设 (${summary}) · 合盖停转 / 唤醒恢复`,
                `Saved preset (${summary}) · Stops on lid close, restores on wake`,
              )
            : t(
                locale,
                '已记住预设 · 合盖停转 / 唤醒恢复',
                'Saved preset · Stops on lid close, restores on wake',
              ),
          options.color,
        ),
      );
      const strategyLine = renderStrategyNoteLine(
        report.persisted,
        locale,
        options.color,
      );
      if (strategyLine !== null) {
        footers.push(strategyLine);
      }
    }
  } else if (report.didPersist === false) {
    const hasManualOnce = report.fans.some((f) => f.mode === 'manual');
    footers.push(
      neutralLine(
        hasManualOnce
          ? t(
              locale,
              '仅本次生效 (--once) · 固定转速不随高温提速, 未改预设',
              'Applied once (--once) · Fixed speed, preset unchanged',
            )
          : t(
              locale,
              '仅本次生效 (--once), 未修改已存预设',
              'Applied once (--once) · Saved preset unchanged',
            ),
        options.color,
      ),
    );
  } else {
    const summary = formatPersistedSummary(report.persisted, locale);
    if (summary !== null) {
      const tagged = appendSavedStrategyTag(summary, report.persisted, locale);
      const savedLabel =
        locale === 'en' ? padEndDisplay('Saved Preset', 14) : '已存预设  ';
      footers.push(neutralLine(`${savedLabel}${tagged}`, options.color));
    } else if (report.persisted !== undefined) {
      const boostVal = resolveBoostTempC(report.persisted);
      const fullVal = resolveBoostFullTempC(report.persisted);
      const boostStr = formatTempValue(boostVal);
      const fullStr = formatTempValue(fullVal);
      const isDefault =
        boostVal === DEFAULT_BOOST_TEMP_C &&
        fullVal === DEFAULT_BOOST_FULL_TEMP_C;
      const boostLabel =
        locale === 'en' ? padEndDisplay('Boost Curve', 14) : '散热曲线  ';
      footers.push(
        neutralLine(
          `${boostLabel}${t(
            locale,
            `${boostStr}°C->${fullStr}°C (${isDefault ? '默认' : '自定义'}, fan boost 可改)`,
            `${boostStr}°C..${fullStr}°C (${isDefault ? 'default' : 'custom'}, change via fan boost)`,
          )}`,
          options.color,
        ),
      );
    }
  }

  if (report.daemonAction === 'installed') {
    footers.push(
      okNoteLine(
        t(
          locale,
          '已自动启用后台守护 (com.iyowei.fan)',
          'Enabled background daemon (com.iyowei.fan)',
        ),
        options.color,
      ),
    );
  } else if (report.daemonAction === 'updated') {
    footers.push(
      okNoteLine(
        report.daemonMigratedFromLegacy === true
          ? t(
              locale,
              '已无损迁移后台守护至原生服务 (com.iyowei.fan)',
              'Migrated background daemon to native helper (com.iyowei.fan)',
            )
          : t(
              locale,
              '已同步更新后台守护 (com.iyowei.fan)',
              'Synced background daemon (com.iyowei.fan)',
            ),
        options.color,
      ),
    );
  }

  for (const warning of report.warnings) {
    footers.push(...renderWarningLines(warning, locale, options.color));
  }
  if (options.extraHint !== undefined) {
    footers.push(
      options.extraHintPrestyled === true
        ? `  ${paint(NEUTRAL_BLOCK, '2', options.color)} ${options.extraHint}`
        : neutralLine(options.extraHint, options.color),
    );
  }
  if (options.extraFooterLine !== undefined) {
    footers.push(options.extraFooterLine);
  }

  if (footers.length > 0) {
    lines.push('', ...footers);
  }
  lines.push('');
  return lines.join('\n');
}

/** 渲染 `--watch` 交互 TTY 原地刷新状态面板 (复用 Apple HIG 仪表盘并附加实时监控底栏) */
export function renderWatchPanel(
  report: FanStatusReport,
  options: {
    timestamp: string;
    intervalSec: number;
    color: boolean;
    locale?: Locale;
  },
): string {
  const locale = options.locale ?? 'zh';
  return renderReport(report, {
    color: options.color,
    json: false,
    locale,
    extraFooterLine: formatWatchFooterLine({
      timestamp: options.timestamp,
      intervalSec: options.intervalSec,
      color: options.color,
      locale,
    }),
  });
}
