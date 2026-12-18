/**
 * `@iyowei/fan-cli` `fan persist` 守护状态面板渲染。
 */
import { type Locale, sanitizeCliText, t } from '@iyowei/cli-i18n';
import {
  DEFAULT_BOOST_FULL_TEMP_C,
  DEFAULT_BOOST_TEMP_C,
  type PersistDaemonStatus,
  formatTempValue,
  resolveBoostFullTempC,
  resolveBoostTempC,
} from '@iyowei/fan';

import {
  formatPersistedSummary,
  headerLines,
  neutralLine,
  padEndDisplay,
  paint,
  warnNoteLine,
} from './render-primitives.ts';

/** 渲染 `fan persist` 守护状态面板 */
export function renderPersistStatus(
  status: PersistDaemonStatus,
  options: {
    color: boolean;
    json: boolean;
    title?: string;
    locale?: Locale;
  },
): string {
  if (options.json) {
    return JSON.stringify(status, null, 2);
  }
  const locale = options.locale ?? 'zh';
  const stateSummary =
    status.stateError !== undefined
      ? t(locale, '状态文件损坏/不可读', 'Corrupted / unreadable')
      : (formatPersistedSummary(status.state, locale) ??
        t(locale, '暂无已存预设', 'None'));
  const dot = status.running
    ? paint('●', '32', options.color)
    : paint('○', '2', options.color);
  const stateLabel =
    locale === 'en'
      ? `${dot} ${status.installed ? 'Installed' : 'Not installed'} · ${status.running ? 'Running' : 'Stopped'} (${sanitizeCliText(status.label)})`
      : `${dot} ${status.installed ? '已安装' : '未安装'} · ${status.running ? '运行中' : '未运行'} (${sanitizeCliText(status.label)})`;

  const ipcRow: readonly [string, string, boolean?][] =
    status.socketPath !== undefined
      ? [
          [
            locale === 'en' ? 'Local IPC' : '本地通道',
            `${
              status.ipcReady === true
                ? paint('●', '32', options.color)
                : paint('○', '2', options.color)
            } ${
              status.ipcReady === true
                ? t(
                    locale,
                    '就绪 (免 sudo 写入)',
                    'Ready (passwordless writes)',
                  )
                : t(locale, '未就绪', 'Inactive')
            } · ${paint(sanitizeCliText(status.socketPath), '2', options.color)}`,
            true,
          ],
        ]
      : [];

  const boostTemp = resolveBoostTempC(status.state);
  const fullTemp = resolveBoostFullTempC(status.state);
  const boostStr = formatTempValue(boostTemp);
  const fullStr = formatTempValue(fullTemp);
  const isDefaultBoost =
    boostTemp === DEFAULT_BOOST_TEMP_C &&
    fullTemp === DEFAULT_BOOST_FULL_TEMP_C;
  const rows: readonly [string, string, boolean?][] =
    locale === 'en'
      ? [
          ['Status', stateLabel, true],
          ['Saved Preset', stateSummary],
          [
            'Boost Curve',
            `${boostStr}°C..${fullStr}°C (${isDefaultBoost ? 'default' : 'custom'}) · linear ramp to max`,
          ],
          [
            'Power Policy',
            `Auto & floor ${boostStr}°C..${fullStr}°C · Lid/sleep auto · Wake restore`,
          ],
          ...ipcRow,
          ['State File', sanitizeCliText(status.statePath)],
          ['Daemon Binary', sanitizeCliText(status.daemonScriptPath)],
          ['Launchd Plist', sanitizeCliText(status.plistPath)],
          ['Log File', sanitizeCliText(status.logPath)],
        ]
      : [
          ['运行状态', stateLabel, true],
          ['已存预设', stateSummary],
          [
            '散热曲线',
            `${boostStr}°C -> ${fullStr}°C (${isDefaultBoost ? '默认' : '自定义'}) · 线性提速至满速`,
          ],
          [
            '守护策略',
            `auto/保底 ${boostStr}°C->${fullStr}°C 提速 · 合盖/睡眠停转 · 唤醒恢复`,
          ],
          ...ipcRow,
          ['状态文件', sanitizeCliText(status.statePath)],
          ['守护程序', sanitizeCliText(status.daemonScriptPath)],
          ['服务配置', sanitizeCliText(status.plistPath)],
          ['运行日志', sanitizeCliText(status.logPath)],
        ];

  const keyCol = locale === 'en' ? 15 : 11;
  const lines: string[] = [
    '',
    ...headerLines(
      options.title ?? t(locale, '持久化守护状态', 'Persistence Daemon'),
      'LaunchDaemon',
      options.color,
      locale,
    ),
    ...rows.map(([label, value, preStyled]) => {
      const paddedKey = padEndDisplay(label, keyCol);
      const valStyled = preStyled ? value : paint(value, '2', options.color);
      return `  ${paint(paddedKey, '1', options.color)}${valStyled}`;
    }),
  ];
  const persistFooters: string[] = [];
  if (status.stateError !== undefined) {
    const stateError = sanitizeCliText(status.stateError);
    persistFooters.push(
      warnNoteLine(
        t(
          locale,
          `状态文件异常: ${stateError}`,
          `State file error: ${stateError}`,
        ),
        options.color,
      ),
    );
  }
  if (!status.installed) {
    persistFooters.push(
      neutralLine(
        t(
          locale,
          '尚未安装守护服务, 运行 fan persist install 即可启用',
          "Daemon is not installed · Run 'fan persist install' to enable",
        ),
        options.color,
      ),
    );
  }
  if (persistFooters.length > 0) {
    lines.push('', ...persistFooters);
  }
  lines.push('');
  return lines.join('\n');
}
