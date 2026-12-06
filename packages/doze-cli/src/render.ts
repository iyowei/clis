/**
 * `@iyowei/doze-cli` 双语视图渲染器: 覆盖休眠报告、可选目标清单、睡眠锁诊断及 SGR 流光等待态。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { renderShimmerText, spinnerFrameAt } from '@iyowei/cli-tty';
import type {
  DozeConfig,
  DozeDoctorReport,
  DozeProgressEvent,
  DozeReport,
} from '@iyowei/doze';

import { localizeDozeWarning } from './localize.ts';
import {
  displayWidth,
  padDisplay,
  paint,
  renderHeader,
  sanitizeOutputLine,
} from './render-primitives.ts';

function localizeStatusText(
  status: DozeReport['status'],
  locale: Locale,
): string {
  switch (status) {
    case 'already-offline':
      return t(locale, '当前已离线 (无需休眠)', 'Already offline');
    case 'dry-run':
      return t(locale, '预览模式 (未执行休眠)', 'Dry run (not executed)');
    case 'asleep':
      return t(locale, '已休眠并确认下线', 'Asleep and confirmed offline');
    case 'dispatched':
      return t(locale, '休眠指令已受理', 'Sleep command dispatched');
    case 'timeout':
      return t(
        locale,
        '已下发休眠但主机超时仍在线',
        'Dispatched, host stayed online until timeout',
      );
  }
}

function statusTone(status: DozeReport['status']): string {
  switch (status) {
    case 'already-offline':
    case 'asleep':
      return '1;32';
    case 'dry-run':
    case 'dispatched':
      return '36';
    case 'timeout':
      return '1;31';
  }
}

function formatHostPort(host: string, port: number): string {
  const clean = sanitizeOutputLine(host);
  const safeHost =
    clean.includes(':') && !clean.startsWith('[') ? `[${clean}]` : clean;
  return `${safeHost}:${String(port)}`;
}

function formatModeLabel(mode: DozeReport['mode'], locale: Locale): string {
  return mode === 'hibernate'
    ? t(locale, '深度休眠 (S4)', 'Hibernate (S4)')
    : t(locale, '睡眠 (Sleep)', 'Sleep');
}

/** 渲染 `doze` 执行结果 (JSON 或双语终端面板) */
export function renderDozeReport(
  report: DozeReport,
  options: { color: boolean; json: boolean; locale: Locale },
): string {
  if (options.json) return JSON.stringify(report, null, 2);

  const { color, locale } = options;
  const safeTarget = sanitizeOutputLine(report.target);
  const lines: string[] = [
    renderHeader(
      t(locale, `目标 ${safeTarget}`, `Target ${safeTarget}`),
      color,
    ),
    '',
  ];

  const rows: Array<readonly [string, string, string?]> = [
    [
      t(locale, '状态', 'Status'),
      localizeStatusText(report.status, locale),
      statusTone(report.status),
    ],
    ['SSH', sanitizeOutputLine(report.ssh), '36'],
    [t(locale, '系统', 'OS'), report.os, undefined],
    [
      t(locale, '模式', 'Mode'),
      formatModeLabel(report.mode, locale),
      undefined,
    ],
  ];

  if (report.host !== undefined) {
    const endpoint = formatHostPort(report.host, report.port ?? 22);
    rows.push([t(locale, '探测', 'Probe'), endpoint, undefined]);
  }
  if (report.plannedCommand !== undefined) {
    rows.push([
      t(locale, '计划', 'Plan'),
      sanitizeOutputLine(report.plannedCommand),
      '2',
    ]);
  }
  if (report.remoteCommand !== undefined) {
    rows.push([
      t(locale, '指令', 'Command'),
      sanitizeOutputLine(report.remoteCommand),
      '2',
    ]);
  }
  rows.push([
    t(locale, '耗时', 'Elapsed'),
    `${(report.elapsedMs / 1000).toFixed(1)}s`,
    '2',
  ]);

  const labelCol = Math.max(...rows.map(([lbl]) => displayWidth(lbl))) + 3;
  for (const [label, value, tone] of rows) {
    const styledVal = tone !== undefined ? paint(value, tone, color) : value;
    lines.push(
      `  ${paint(padDisplay(label, labelCol), '2', color)}${styledVal}`,
    );
  }

  for (const warn of report.warnings) {
    lines.push(`  ${paint('!', '33', color)} ${localizeDozeWarning(warn)}`);
  }

  return lines.join('\n');
}

/** 渲染 `doze list` 可选配置清单 */
export function renderListReport(
  configPath: string,
  config: DozeConfig | null,
  options: { color: boolean; json: boolean; locale: Locale },
): string {
  if (options.json) {
    return JSON.stringify(
      {
        configPath,
        defaultTarget: config?.defaultTarget ?? null,
        targets: config?.targets ?? {},
      },
      null,
      2,
    );
  }

  const { color, locale } = options;
  const lines: string[] = [
    renderHeader(t(locale, '已保存休眠目标', 'Saved Doze Targets'), color),
    `  ${paint(t(locale, '配置文件:', 'Config file:'), '2', color)} ${sanitizeOutputLine(configPath)}`,
    '',
  ];

  if (config === null || Object.keys(config.targets).length === 0) {
    lines.push(
      `  ${paint(
        t(
          locale,
          '尚无保存目标 (可直接运行 doze <ssh-host>, 或运行 doze init 保存默认主机)。',
          'No saved targets yet (run `doze <ssh-host>` directly, or `doze init` to save defaults).',
        ),
        '33',
        color,
      )}`,
    );
    return lines.join('\n');
  }

  const entries = Object.entries(config.targets).sort(([a], [b]) =>
    a.localeCompare(b),
  );
  const nameCol = Math.max(...entries.map(([k]) => displayWidth(k))) + 4;
  for (const [name, entry] of entries) {
    const isDef = config.defaultTarget === name;
    const mark = isDef ? paint('*', '32', color) : ' ';
    const nameStyled = paint(
      padDisplay(sanitizeOutputLine(name), nameCol),
      isDef ? '1;36' : '36',
      color,
    );
    const osTag = entry.os ?? 'auto';
    const modeTag = entry.hibernate === true ? ' · hibernate' : '';
    lines.push(
      `  ${mark} ${nameStyled}${sanitizeOutputLine(entry.ssh)}  ${paint(`(${osTag}${modeTag})`, '2', color)}`,
    );
  }

  return lines.join('\n');
}

function formatConfigState(
  report: DozeDoctorReport,
  color: boolean,
  locale: Locale,
): string {
  if (!report.configExists) {
    return paint(
      t(locale, '未创建 (免配置模式)', 'Absent (zero-config mode)'),
      '2',
      color,
    );
  }
  if (report.configError !== undefined) {
    return paint(sanitizeOutputLine(report.configError), '31', color);
  }
  return paint(t(locale, '正常', 'OK'), '32', color);
}

/** 渲染 `doze doctor` 只读诊断与唤醒锁面板 */
export function renderDoctorReport(
  report: DozeDoctorReport,
  options: { color: boolean; json: boolean; locale: Locale },
): string {
  if (options.json) return JSON.stringify(report, null, 2);

  const { color, locale } = options;
  const lines: string[] = [
    renderHeader(
      t(locale, '远程休眠只读诊断', 'Remote Sleep Diagnostics'),
      color,
    ),
    '',
  ];

  lines.push(
    `  ${paint(t(locale, '配置:', 'Config:'), '2', color)} ${sanitizeOutputLine(report.configPath)} (${formatConfigState(report, color, locale)})`,
  );
  const sshBinLabel = report.sshBinAvailable
    ? paint(sanitizeOutputLine(report.sshBin ?? 'ssh'), '32', color)
    : paint(t(locale, '未找到', 'Not found'), '31', color);
  lines.push(`  ${paint('SSH:', '2', color)} ${sshBinLabel}`);

  if (report.targetName !== undefined) {
    lines.push('');
    const targetLabel = sanitizeOutputLine(report.targetName);
    const sshReach =
      report.sshReachable === true
        ? paint(t(locale, '免密 SSH 可达', 'SSH reachable'), '32', color)
        : paint(t(locale, 'SSH 不可达', 'SSH unreachable'), '31', color);
    lines.push(
      `  ${paint(t(locale, '目标:', 'Target:'), '2', color)} ${paint(targetLabel, '36', color)} (${sshReach})`,
    );

    if (report.tcpReachable !== undefined) {
      const tcpText = report.tcpReachable
        ? paint(
            t(
              locale,
              `在线 (${String(report.tcpLatencyMs ?? 0)}ms)`,
              `Online (${String(report.tcpLatencyMs ?? 0)}ms)`,
            ),
            '32',
            color,
          )
        : paint(
            t(locale, '当前离线或端口不可达', 'Offline / port unreachable'),
            '33',
            color,
          );
      lines.push(`  ${paint('TCP:', '2', color)} ${tcpText}`);
    }

    if (report.remoteOs !== undefined) {
      lines.push(
        `  ${paint(t(locale, '远端系统:', 'Remote OS:'), '2', color)} ${report.remoteOs}`,
      );
    }
    if (report.canSleep !== undefined) {
      const permText = report.canSleep
        ? paint(t(locale, '具备休眠条件', 'Sleep ready'), '32', color)
        : paint(
            t(
              locale,
              '不具备休眠条件或缺少特权',
              'Not ready / missing privilege',
            ),
            '31',
            color,
          );
      const cmdNote =
        report.sleepCommand !== undefined
          ? ` · ${paint(sanitizeOutputLine(report.sleepCommand), '2', color)}`
          : '';
      lines.push(
        `  ${paint(t(locale, '休眠能力:', 'Sleep Cap:'), '2', color)} ${permText}${cmdNote}`,
      );
    }
    if (report.suspendAllowed !== undefined) {
      const susText = report.suspendAllowed
        ? paint(t(locale, '支持 (S1–S3)', 'Available (S1-S3)'), '32', color)
        : paint(
            t(locale, '无 S1–S3 (可能为 S0ix 或 VM)', 'No S1-S3 (S0ix or VM)'),
            '2',
            color,
          );
      lines.push(
        `  ${paint(t(locale, '硬件睡眠:', 'S1-S3 Cap:'), '2', color)} ${susText}`,
      );
    }
    if (report.hibernateAllowed !== undefined) {
      const hibText = report.hibernateAllowed
        ? paint(t(locale, '支持 (S4)', 'Available (S4)'), '32', color)
        : paint(
            t(locale, '不支持 / 已禁用', 'Unavailable / disabled'),
            '2',
            color,
          );
      lines.push(
        `  ${paint(t(locale, '深度休眠:', 'Hibernate:'), '2', color)} ${hibText}`,
      );
    }

    if (report.sshReachable === true && report.remoteOs !== undefined) {
      lines.push('');
      lines.push(
        `  ${paint(t(locale, '活跃睡眠阻塞项 (唤醒锁):', 'Active Sleep Blockers:'), '1', color)}`,
      );
      if (report.blockersNote !== undefined) {
        lines.push(
          `    ${paint('!', '33', color)} ${sanitizeOutputLine(report.blockersNote)}`,
        );
      } else if (report.blockers.length === 0) {
        lines.push(
          `    ${paint('✓', '32', color)} ${t(locale, '未发现阻止休眠的活跃进程', 'No active sleep blockers detected')}`,
        );
      } else {
        for (const b of report.blockers) {
          const reason = b.reason ? ` — ${sanitizeOutputLine(b.reason)}` : '';
          lines.push(
            `    ${paint('!', '33', color)} [${sanitizeOutputLine(b.category)}] ${sanitizeOutputLine(b.process)}${reason}`,
          );
        }
      }
    }
  }

  if (report.error !== undefined) {
    lines.push('');
    lines.push(
      `  ${paint('✗', '1;31', color)} ${sanitizeOutputLine(report.error)}`,
    );
  }

  return lines.join('\n');
}

/** 将远程休眠进度事件渲染为单行流光指示文本 */
export function renderProgressLine(
  event: DozeProgressEvent,
  tick: number,
  color: boolean,
  locale: Locale,
): string {
  const glyph = paint(spinnerFrameAt(tick), '36', color);
  if (event.phase === 'precheck') {
    const msg = t(
      locale,
      `正在预检 ${sanitizeOutputLine(event.host)}:${String(event.port)}…`,
      `Checking ${sanitizeOutputLine(event.host)}:${String(event.port)}…`,
    );
    return `${glyph} ${renderShimmerText(msg, tick, color)}`;
  }
  if (event.phase === 'detect-os') {
    const msg = t(
      locale,
      `正在识别远端系统 (${sanitizeOutputLine(event.ssh)})…`,
      `Detecting remote OS (${sanitizeOutputLine(event.ssh)})…`,
    );
    return `${glyph} ${renderShimmerText(msg, tick, color)}`;
  }
  if (event.phase === 'dispatch') {
    const actionLabel =
      event.mode === 'hibernate'
        ? t(locale, '深度休眠', 'hibernation')
        : t(locale, '休眠', 'sleep');
    const msg = t(
      locale,
      `正在向 ${sanitizeOutputLine(event.ssh)} (${event.os}) 下发${actionLabel}指令…`,
      `Dispatching ${actionLabel} to ${sanitizeOutputLine(event.ssh)} (${event.os})…`,
    );
    return `${glyph} ${renderShimmerText(msg, tick, color)}`;
  }
  const sec = (event.elapsedMs / 1000).toFixed(1);
  const maxSec = String(Math.round(event.timeoutMs / 1000));
  const msg = t(
    locale,
    `已受理休眠, 正在确认 ${sanitizeOutputLine(event.endpoint)} 下线 (${sec}s / ${maxSec}s)…`,
    `Waiting for ${sanitizeOutputLine(event.endpoint)} to go offline (${sec}s / ${maxSec}s)…`,
  );
  return `${glyph} ${renderShimmerText(msg, tick, color)}`;
}
