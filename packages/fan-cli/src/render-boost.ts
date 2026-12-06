/**
 * `@iyowei/fan-cli` `fan boost` 子命令只读状态面板与阈值保存回执渲染。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import {
  AUTO_RELEASE_HYSTERESIS_C,
  DEFAULT_BOOST_FULL_TEMP_C,
  DEFAULT_BOOST_TEMP_C,
  type FanPersistedState,
  type FanStatusReport,
  MAX_BOOST_FULL_TEMP_C,
  MAX_BOOST_TEMP_C,
  MIN_BOOST_FULL_TEMP_C,
  MIN_BOOST_SPAN_C,
  MIN_BOOST_TEMP_C,
  formatTempValue,
  resolveBoostFullTempC,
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
  boostFullTemp?: string,
): BoostMutationAction | undefined {
  if (command !== 'boost' || boostTemp === undefined) return undefined;
  return boostFullTemp === undefined &&
    /^(?:default|reset)$/i.test(boostTemp.trim())
    ? 'reset'
    : 'set';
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
  const effFull = resolveBoostFullTempC(persisted);
  const effStr = formatTempValue(eff);
  const fullStr = formatTempValue(effFull);
  const lines: string[] = [
    okNoteLine(
      action === 'reset'
        ? t(
            locale,
            `已恢复默认积极散热曲线 (${effStr}°C 起线性提速 -> ${fullStr}°C 满速)`,
            `Reset boost curve to default (linear ${effStr}°C..${fullStr}°C)`,
          )
        : t(
            locale,
            `已保存积极散热曲线 (${effStr}°C 起线性提速 -> ${fullStr}°C 满速)`,
            `Saved boost curve (linear ${effStr}°C..${fullStr}°C)`,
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
  const boostFullTempC = resolveBoostFullTempC(report.persisted);
  const isDefault =
    boostTempC === DEFAULT_BOOST_TEMP_C &&
    boostFullTempC === DEFAULT_BOOST_FULL_TEMP_C;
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
        fullTempC: boostFullTempC,
        defaultFullTempC: DEFAULT_BOOST_FULL_TEMP_C,
        minFullTempC: MIN_BOOST_FULL_TEMP_C,
        maxFullTempC: MAX_BOOST_FULL_TEMP_C,
        minSpanC: MIN_BOOST_SPAN_C,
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
  const fullStr = formatTempValue(boostFullTempC);
  const startRange = `${String(MIN_BOOST_TEMP_C)}–${String(MAX_BOOST_TEMP_C)}°C`;
  const fullRange = `${String(MIN_BOOST_FULL_TEMP_C)}–${String(MAX_BOOST_FULL_TEMP_C)}°C`;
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
            'Active Range',
            `${boostStr}°C..${fullStr}°C (${isDefault ? 'default · aggressive' : 'custom'})`,
          ],
          [
            'Boost Curve',
            `Linear ${boostStr}°C..${fullStr}°C -> max · auto releases <= ${releaseStr}°C`,
          ],
          [
            'Allowed',
            `Start temp ${startRange} · Full-speed temp ${fullRange} (span >= ${String(MIN_BOOST_SPAN_C)}°C)`,
          ],
          ['Applies To', 'auto & floor presets (excludes --fixed / --once)'],
          ['Saved Preset', presetSummary],
        ]
      : [
          [
            '当前温区',
            `${boostStr}°C -> ${fullStr}°C (${isDefault ? '默认 · 积极散热' : '自定义'})`,
          ],
          [
            '散热曲线',
            `${boostStr}°C 起线性提速 -> ${fullStr}°C 满速 · auto <= ${releaseStr}°C 释放回自动`,
          ],
          [
            '可调范围',
            `起始温度 ${startRange} · 满速温度 ${fullRange} (间隔 >= ${String(MIN_BOOST_SPAN_C)}°C)`,
          ],
          ['作用范围', 'auto 与保底下限模式 (--fixed / --once 除外)'],
          ['已存预设', presetSummary],
        ];
  const keyCol = locale === 'en' ? 15 : 11;
  const lines: string[] = [
    '',
    ...headerLines(
      t(locale, '积极散热曲线', 'Thermal Boost Curve'),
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
        '默认策略散热很积极 · 想更安静可运行 fan boost 55 80 (default 恢复默认)',
        "Aggressive default · Run 'fan boost 55 80' to soften ('default' resets)",
      ),
      options.color,
    ),
  );
  lines.push('', ...footers, '');
  return lines.join('\n');
}
