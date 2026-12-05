/**
 * `@iyowei/fan-cli` `fan boost` 子命令只读状态面板与阈值保存回执渲染。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import {
  AUTO_RELEASE_HYSTERESIS_C,
  DEFAULT_BOOST_TEMP_C,
  type FanPersistedState,
  type FanStatusReport,
  MAX_BOOST_TEMP_C,
  MIN_BOOST_TEMP_C,
  TEMP_BOOST_FULL_C,
  formatTempValue,
  resolveBoostTempC,
} from '@iyowei/fan';

import {
  appendSavedStrategyTag,
  formatHeaderTempTag,
  formatPersistedSummary,
  headerLines,
  neutralLine,
  okNoteLine,
  padEndDisplay,
  paint,
  renderWarningLines,
} from './render-primitives.ts';

export type BoostMutationAction = 'set' | 'reset';

export function resolveBoostMutationAction(
  command: string,
  boostTemp: string | undefined,
): BoostMutationAction | undefined {
  if (command !== 'boost' || boostTemp === undefined) return undefined;
  return /^(?:default|reset)$/i.test(boostTemp.trim()) ? 'reset' : 'set';
}

/** 判断持久化预设中是否包含受积极散热阈值影响的条目 (`auto` 或保底 `floor`) */
export function hasThermalManagedPreset(
  state: FanPersistedState | null | undefined,
): boolean {
  if (state === null || state === undefined) return false;
  return Object.values(state.fans).some(
    (entry) =>
      entry.mode === 'auto' ||
      (entry.mode === 'manual' &&
        entry.strategy !== 'fixed' &&
        !(entry.kind === 'percent' && entry.value >= 100)),
  );
}

export function buildBoostFooterLines(input: {
  persisted: FanPersistedState | null | undefined;
  action: BoostMutationAction;
  locale: Locale;
  color: boolean;
}): string[] {
  const { persisted, action, locale, color } = input;
  const eff = resolveBoostTempC(persisted);
  const effStr = formatTempValue(eff);
  const fullStr = String(TEMP_BOOST_FULL_C);
  const lines: string[] = [
    okNoteLine(
      action === 'reset'
        ? t(
            locale,
            `已恢复默认积极散热阈值 (${effStr}°C · ${effStr}°C 起提速 -> ${fullStr}°C 满速)`,
            `Reset boost threshold to default (${effStr}°C · ${effStr}°C..${fullStr}°C)`,
          )
        : t(
            locale,
            `已保存积极散热阈值 (${effStr}°C · ${effStr}°C 起提速 -> ${fullStr}°C 满速)`,
            `Saved boost threshold (${effStr}°C · ramps ${effStr}°C..${fullStr}°C)`,
          ),
      color,
    ),
  ];
  const summary = formatPersistedSummary(persisted, locale);
  if (summary !== null) {
    const tagged = appendSavedStrategyTag(summary, persisted, locale);
    const savedLabel =
      locale === 'en' ? padEndDisplay('Saved Preset', 14) : '已存预设  ';
    lines.push(neutralLine(`${savedLabel}${tagged}`, color));
  } else {
    lines.push(
      neutralLine(
        t(
          locale,
          '尚未保存风扇预设 · 运行 fan auto 或 fan set <转速> 启用温控守护',
          "No fan preset yet · Run 'fan auto' or 'fan set <speed>' to enable",
        ),
        color,
      ),
    );
  }
  return lines;
}

/** 渲染 `fan boost` (无参只读) 面板或结构化 JSON */
export function renderBoostStatus(
  report: FanStatusReport,
  options: { color: boolean; json: boolean; locale?: Locale },
): string {
  const locale = options.locale ?? 'zh';
  const boostTempC = resolveBoostTempC(report.persisted);
  const isDefault = boostTempC === DEFAULT_BOOST_TEMP_C;
  const autoReleaseTempC =
    Math.round((boostTempC - AUTO_RELEASE_HYSTERESIS_C) * 10) / 10;

  if (options.json) {
    return JSON.stringify(
      {
        boostTempC,
        defaultBoostTempC: DEFAULT_BOOST_TEMP_C,
        isDefault,
        minTempC: MIN_BOOST_TEMP_C,
        maxTempC: MAX_BOOST_TEMP_C,
        fullTempC: TEMP_BOOST_FULL_C,
        autoReleaseTempC,
        ...(report.hotspotTempC !== undefined
          ? { hotspotTempC: report.hotspotTempC }
          : {}),
        persisted: report.persisted ?? null,
        fans: report.fans,
        warnings: report.warnings,
      },
      null,
      2,
    );
  }

  const boostStr = formatTempValue(boostTempC);
  const releaseStr = formatTempValue(autoReleaseTempC);
  const fullStr = String(TEMP_BOOST_FULL_C);
  const rangeStr = `${String(MIN_BOOST_TEMP_C)}–${String(MAX_BOOST_TEMP_C)}°C`;
  const presetRaw = formatPersistedSummary(report.persisted, locale);
  const presetSummary =
    presetRaw !== null
      ? appendSavedStrategyTag(presetRaw, report.persisted, locale)
      : t(locale, '暂无已存预设', 'None');
  const rightTag = formatHeaderTempTag(
    report.hotspotTempC,
    options.color,
    locale,
  );
  const rows: readonly [string, string][] =
    locale === 'en'
      ? [
          [
            'Start Temp',
            `${boostStr}°C (${isDefault ? 'default' : 'custom'}) · allowed ${rangeStr}`,
          ],
          [
            'Boost Curve',
            `Ramps ${boostStr}°C..${fullStr}°C · auto releases <= ${releaseStr}°C`,
          ],
          ['Applies To', 'auto & floor presets (excludes --fixed / --once)'],
          ['Saved Preset', presetSummary],
        ]
      : [
          [
            '起始阈值',
            `${boostStr}°C (${isDefault ? '默认' : '自定义'}) · 允许范围 ${rangeStr}`,
          ],
          [
            '散热曲线',
            `${boostStr}°C 起提速 -> ${fullStr}°C 满速 · auto <= ${releaseStr}°C 释放回自动`,
          ],
          ['作用范围', 'auto 与保底下限模式 (--fixed / --once 除外)'],
          ['已存预设', presetSummary],
        ];
  const keyCol = locale === 'en' ? 15 : 11;
  const lines: string[] = [
    '',
    ...headerLines(
      t(locale, '积极散热阈值', 'Thermal Boost Threshold'),
      rightTag.plain,
      options.color,
      locale,
      rightTag.styled,
    ),
    ...rows.map(([label, value]) => {
      const paddedKey = padEndDisplay(label, keyCol);
      return `  ${paint(paddedKey, '1', options.color)}${paint(value, '2', options.color)}`;
    }),
  ];
  const footers: string[] = [];
  for (const warning of report.warnings) {
    footers.push(...renderWarningLines(warning, locale, options.color));
  }
  footers.push(
    neutralLine(
      t(
        locale,
        `运行 fan boost 55 改阈值, 或 fan boost default 恢复 ${String(DEFAULT_BOOST_TEMP_C)}°C`,
        `Run 'fan boost 55' to change, or 'fan boost default' for ${String(DEFAULT_BOOST_TEMP_C)}°C`,
      ),
      options.color,
    ),
  );
  lines.push('', ...footers, '');
  return lines.join('\n');
}
