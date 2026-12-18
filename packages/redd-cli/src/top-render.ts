/**
 * `redd top` 纯终端帧渲染引擎 (零副作用, 严格尊重 `NO_COLOR` 与双语零 CJK):
 * 涵盖内存/RSS/碎片率、命中率/驱逐/OPS、连接数仪表条,
 * 以及 3 大视图: [1] ACL 应用与 Pub/Sub 频道、[2] 命令耗时与 Slowlog、[3] 持久化与键空间。
 */
import { type Locale, sanitizeCliText, t } from '@iyowei/cli-i18n';
import type { RedisTopSnapshot } from '@iyowei/redd';

import {
  displayWidth,
  padEndDisplay,
  palette,
  truncateDisplay,
} from './ui/ansi.ts';

export interface RenderRedisTopOptions {
  snapshot: RedisTopSnapshot;
  tab: 1 | 2 | 3;
  paused: boolean;
  intervalSec: number;
  locale: Locale;
  cols: number;
  isLive: boolean;
  lastError?: string;
}

const formatBytes = (bytes: number): string => {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  if (bytes >= 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
  }
  if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  }
  if (bytes >= 1024) {
    return `${(bytes / 1024).toFixed(1)} KiB`;
  }
  return `${Math.round(bytes)} B`;
};

const formatDuration = (sec: number): string => {
  const s = Math.max(0, Math.floor(sec));
  const days = Math.floor(s / 86_400);
  const hours = Math.floor((s % 86_400) / 3600);
  const mins = Math.floor((s % 3600) / 60);
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${mins}m`;
  if (mins > 0) return `${mins}m ${s % 60}s`;
  return `${s}s`;
};

const renderMeterBar = (
  pct: number,
  width: number,
  warnAt = 75,
  critAt = 90,
): string => {
  const clamped = Math.max(0, Math.min(100, pct));
  const filled = Math.round((clamped / 100) * width);
  const fillStr = '█'.repeat(filled);
  const emptyStr = '░'.repeat(Math.max(0, width - filled));
  let coloredFill = palette.green(fillStr);
  if (clamped >= critAt) coloredFill = palette.red(fillStr, true);
  else if (clamped >= warnAt) coloredFill = palette.amber(fillStr);
  return `${coloredFill}${palette.dim(emptyStr)}`;
};

const fitLine = (line: string, cols: number): string =>
  truncateDisplay(line, Math.max(40, cols));

/** 剥除服务端/客户端可控文本中的 ANSI/OSC/C0/C1/BiDi 控制序列, 防止终端转义注入 */
const safeField = (raw: string | undefined): string =>
  raw === undefined ? '' : sanitizeCliText(raw);

const renderHeaderBlock = (opts: RenderRedisTopOptions): string[] => {
  const { snapshot: s, locale, cols, paused, intervalSec, isLive } = opts;
  const w = Math.max(60, Math.min(120, cols));
  const rule = palette.rule('─'.repeat(w));
  let modeBadge = palette.subtleBadge('SNAPSHOT');
  if (isLive) {
    modeBadge = paused
      ? palette.amber('[PAUSED]', true)
      : palette.badge('LIVE');
  }
  const head =
    `  ${palette.title('redd top')} ${modeBadge}  ` +
    `${palette.mono(safeField(s.target.deployId))} ${palette.dim(`(${safeField(s.target.hostLabel)})`)}  ` +
    `${palette.muted(`Redis ${safeField(s.server.version)} · ${safeField(s.server.mode)}/${safeField(s.persistence.role)} · up ${formatDuration(s.server.uptimeSec)}`)}`;
  const meta =
    `  ${palette.dim(t(locale, '采样时间', 'Sampled'))} ${palette.muted(s.collectedAt.slice(11, 19))}  ` +
    `${palette.dim(t(locale, '耗时', 'RTT'))} ${palette.muted(`${s.durationMs}ms`)}` +
    (isLive
      ? `  ${palette.dim(t(locale, '刷新', 'Every'))} ${palette.muted(`${intervalSec}s`)}`
      : '');
  const lines = [fitLine(head, w), fitLine(meta, w), rule];
  if (opts.lastError) {
    lines.push(
      fitLine(`  ${palette.red(`! ${safeField(opts.lastError)}`, true)}`, w),
    );
  }
  return lines;
};

const renderGaugesBlock = (opts: RenderRedisTopOptions): string[] => {
  const { snapshot: s, locale, cols } = opts;
  const w = Math.max(60, Math.min(120, cols));
  const barW = w >= 92 ? 18 : 12;

  const memLabel = padEndDisplay(
    palette.title(t(locale, '内存', 'Memory')),
    10,
  );
  const maxStr =
    s.memory.maxBytes > 0 ? formatBytes(s.memory.maxBytes) : 'unlimited';
  const fragText = `${s.memory.fragRatio.toFixed(2)}x`;
  const fragStyled =
    s.memory.usedBytes >= 32 * 1024 * 1024 && s.memory.fragRatio > 1.5
      ? palette.amber(fragText, true)
      : palette.muted(fragText);
  const memLine =
    `  ${memLabel} [${renderMeterBar(s.memory.usedPct, barW, 75, 90)}] ` +
    `${palette.title(`${formatBytes(s.memory.usedBytes)} / ${maxStr}`)} ` +
    `(${s.memory.usedPct.toFixed(1)}%)  ` +
    `${palette.muted(`RSS ${formatBytes(s.memory.rssBytes)} · frag `)}${fragStyled} ` +
    `${palette.dim(`(alloc ${s.memory.allocatorFragRatio.toFixed(2)}x · ${safeField(s.memory.maxmemoryPolicy)})`)}`;

  const cliLabel = padEndDisplay(
    palette.title(t(locale, '连接数', 'Clients')),
    10,
  );
  const cliLine =
    `  ${cliLabel} [${renderMeterBar(s.clients.usedPct, barW, 75, 90)}] ` +
    `${palette.title(`${s.clients.connected}/${s.clients.maxclients}`)} ` +
    `(${s.clients.usedPct.toFixed(1)}%)  ` +
    `${palette.muted(`pubsub ${s.clients.pubsub} · blocked ${s.clients.blocked} · rejected ${s.stats.rejectedConnections}`)}`;

  const hitLabel = padEndDisplay(
    palette.title(t(locale, '命中/吞吐', 'Hit/Ops')),
    10,
  );
  const hitTone =
    s.stats.cumulativeHitRatePct >= 90
      ? palette.green(`${s.stats.cumulativeHitRatePct.toFixed(1)}%`, true)
      : palette.amber(`${s.stats.cumulativeHitRatePct.toFixed(1)}%`, true);
  const deltaHit =
    s.stats.intervalHitRatePct !== null
      ? ` (Δ ${s.stats.intervalHitRatePct.toFixed(1)}%)`
      : '';
  const evictText =
    s.stats.evictedKeysPerSec > 0
      ? palette.red(`${s.stats.evictedKeysPerSec}/s`, true)
      : palette.muted(`${s.stats.evictedKeysPerSec}/s`);
  const hitLine =
    `  ${hitLabel} Hit ${hitTone}${palette.muted(deltaHit)}  ·  ` +
    `${palette.title(`${s.stats.opsPerSec} ops/s`)}  ·  ` +
    `${palette.muted(`net ↓${s.stats.inputKbps} ↑${s.stats.outputKbps} KB/s`)}  ·  ` +
    `${palette.dim('evict ')}${evictText} ${palette.dim(`(tot ${s.stats.evictedKeysTotal})`)}`;

  const lines = [memLine, cliLine, hitLine].map((l) => fitLine(l, w));
  if (s.warnings.length > 0) {
    lines.push('');
    for (const warn of s.warnings.slice(0, 3)) {
      lines.push(
        fitLine(
          `  ${palette.amber('!', true)} ${palette.amber(safeField(warn))}`,
          w,
        ),
      );
    }
  }
  return lines;
};

const renderAclAndPubsubSection = (opts: RenderRedisTopOptions): string[] => {
  const { snapshot: s, locale, cols } = opts;
  const w = Math.max(60, Math.min(120, cols));
  const lines: string[] = [
    fitLine(
      `  ${palette.blue(t(locale, 'ACL 用户连接分布 (CLIENT LIST)', 'ACL User Connections (CLIENT LIST)'), true)}`,
      w,
    ),
  ];
  const hdr =
    `  ${padEndDisplay(palette.dim('ACL USER'), 14)} ` +
    `${padEndDisplay(palette.dim('APP / PREFIX'), 18)} ` +
    `${padEndDisplay(palette.dim('TOTAL'), 7)} ` +
    `${padEndDisplay(palette.dim('NORM/SUB'), 10)} ` +
    `${padEndDisplay(palette.dim('MAX IDLE'), 10)} ` +
    `${palette.dim('MEM')}`;
  lines.push(fitLine(hdr, w));

  if (s.aclUsers.length === 0) {
    lines.push(
      fitLine(
        `  ${palette.dim(t(locale, '(暂无客户端连接记录)', '(no client connections reported)'))}`,
        w,
      ),
    );
  } else {
    for (const u of s.aclUsers.slice(0, 10)) {
      const userName = safeField(u.user);
      const nameStyled = u.isSystem
        ? palette.dim(userName)
        : palette.primary(userName);
      let scope = '-';
      if (u.isSystem) scope = '[system]';
      else if (u.keyPrefix) {
        scope = `${safeField(u.appName ?? u.user)} (${safeField(u.keyPrefix)}:*)`;
      } else if (u.appName) scope = safeField(u.appName);
      const row =
        `  ${padEndDisplay(truncateDisplay(nameStyled, 14), 14)} ` +
        `${padEndDisplay(truncateDisplay(palette.muted(scope), 18), 18)} ` +
        `${padEndDisplay(palette.title(String(u.total)), 7)} ` +
        `${padEndDisplay(palette.muted(`${u.normal}/${u.pubsub}`), 10)} ` +
        `${padEndDisplay(palette.muted(`${u.maxIdleSec}s`), 10)} ` +
        `${palette.dim(formatBytes(u.totalMemBytes))}`;
      lines.push(fitLine(row, w));
    }
  }

  lines.push('');
  lines.push(
    fitLine(
      `  ${palette.blue(t(locale, '活跃 Pub/Sub 频道 (PUBSUB NUMSUB)', 'Active Pub/Sub Channels (PUBSUB NUMSUB)'), true)}`,
      w,
    ),
  );
  if (s.pubsubChannels.length === 0) {
    lines.push(
      fitLine(
        `  ${palette.dim(t(locale, '(当前无活跃 Pub/Sub 订阅频道)', '(no active Pub/Sub channels)'))}`,
        w,
      ),
    );
  } else {
    for (const ch of s.pubsubChannels.slice(0, 10)) {
      const subBadge =
        ch.subscribers > 0
          ? palette.green(`${ch.subscribers} sub`, true)
          : palette.amber('0 sub', true);
      lines.push(
        fitLine(
          `    ${palette.mono(padEndDisplay(truncateDisplay(safeField(ch.channel), 36), 36))}  ${subBadge}`,
          w,
        ),
      );
    }
  }
  return lines;
};

const renderCommandsAndSlowlogSection = (
  opts: RenderRedisTopOptions,
): string[] => {
  const { snapshot: s, locale, cols } = opts;
  const w = Math.max(60, Math.min(120, cols));
  const lines: string[] = [
    fitLine(
      `  ${palette.blue(t(locale, '命令吞吐与耗时 (INFO commandstats)', 'Command Throughput & Latency (INFO commandstats)'), true)}`,
      w,
    ),
  ];
  const hdr =
    `  ${padEndDisplay(palette.dim('COMMAND'), 18)} ` +
    `${padEndDisplay(palette.dim('QPS'), 10)} ` +
    `${padEndDisplay(palette.dim('CALLS'), 12)} ` +
    `${padEndDisplay(palette.dim('AVG µs'), 10)} ` +
    `${palette.dim('Δ µs')}`;
  lines.push(fitLine(hdr, w));

  for (const c of s.commandStats.slice(0, 10)) {
    const qpsStr = s.stats.isDelta ? `${c.callsPerSec.toFixed(1)}/s` : '--';
    const avgStyled =
      c.usecPerCall >= 1000
        ? palette.amber(`${c.usecPerCall.toFixed(1)}`, true)
        : palette.muted(`${c.usecPerCall.toFixed(1)}`);
    const deltaUs =
      c.intervalUsecPerCall !== null
        ? `${c.intervalUsecPerCall.toFixed(1)}`
        : '--';
    const row =
      `  ${padEndDisplay(palette.mono(safeField(c.command)), 18)} ` +
      `${padEndDisplay(palette.title(qpsStr), 10)} ` +
      `${padEndDisplay(palette.muted(String(c.calls)), 12)} ` +
      `${padEndDisplay(avgStyled, 10)} ` +
      `${palette.dim(deltaUs)}`;
    lines.push(fitLine(row, w));
  }

  lines.push('');
  lines.push(
    fitLine(
      `  ${palette.blue(t(locale, '慢查询日志 (SLOWLOG GET 16)', 'Slowlog (SLOWLOG GET 16)'), true)}`,
      w,
    ),
  );
  if (s.slowlog.length === 0) {
    lines.push(
      fitLine(
        `  ${palette.green('✓', true)} ${palette.muted(t(locale, 'Slowlog 为空 (无超阈值慢命令)', 'Slowlog is empty (no slow commands recorded)'))}`,
        w,
      ),
    );
  } else {
    for (const item of s.slowlog.slice(0, 8)) {
      const durMs = `${(item.durationMicros / 1000).toFixed(2)}ms`;
      const durStyled =
        item.durationMicros >= 10_000
          ? palette.red(durMs, true)
          : palette.amber(durMs);
      lines.push(
        fitLine(
          `    ${padEndDisplay(durStyled, 10)} ${palette.primary(safeField(item.command))} ${palette.dim(safeField(item.clientAddr))}`,
          w,
        ),
      );
    }
  }
  return lines;
};

const renderPersistenceAndKeyspaceSection = (
  opts: RenderRedisTopOptions,
): string[] => {
  const { snapshot: s, locale, cols } = opts;
  const w = Math.max(60, Math.min(120, cols));
  const lines: string[] = [
    fitLine(
      `  ${palette.blue(t(locale, '持久化、复制与键空间', 'Persistence, Replication & Keyspace'), true)}`,
      w,
    ),
    fitLine(
      `  ${palette.muted(
        `Mode: ${safeField(s.target.persistence ?? 'unknown')} · AOF: ${s.persistence.aofEnabled ? 'on' : 'off'} · RDB: ${safeField(s.persistence.rdbLastBgsaveStatus)} (dirty ${s.persistence.rdbChangesSinceLastSave}) · Role: ${safeField(s.persistence.role)} (replicas ${s.persistence.connectedSlaves}) · hz ${s.server.hz}`,
      )}`,
      w,
    ),
    '',
  ];
  if (s.keyspace.length === 0) {
    lines.push(
      fitLine(
        `  ${palette.dim(t(locale, '(键空间为空: 0 个键)', '(keyspace empty: 0 keys)'))}`,
        w,
      ),
    );
  } else {
    const hdr =
      `  ${padEndDisplay(palette.dim('DB'), 8)} ` +
      `${padEndDisplay(palette.dim('KEYS'), 12)} ` +
      `${padEndDisplay(palette.dim('EXPIRES'), 12)} ` +
      `${palette.dim('AVG TTL')}`;
    lines.push(fitLine(hdr, w));
    for (const db of s.keyspace) {
      const ttlStr =
        db.avgTtlMs > 0 ? formatDuration(Math.round(db.avgTtlMs / 1000)) : '-';
      lines.push(
        fitLine(
          `  ${padEndDisplay(palette.mono(safeField(db.db)), 8)} ` +
            `${padEndDisplay(palette.title(String(db.keys)), 12)} ` +
            `${padEndDisplay(palette.muted(String(db.expires)), 12)} ` +
            `${palette.dim(ttlStr)}`,
          w,
        ),
      );
    }
  }
  return lines;
};

const renderTabsBar = (tab: 1 | 2 | 3, locale: Locale): string => {
  const labels: Array<[1 | 2 | 3, string]> = [
    [1, t(locale, '1 ACL 与 Pub/Sub', '1 ACL & Pub/Sub')],
    [2, t(locale, '2 命令耗时/Slowlog', '2 Cmds & Slowlog')],
    [3, t(locale, '3 持久化与键空间', '3 Runtime & Keys')],
  ];
  return `  ${labels
    .map(([id, label]) =>
      id === tab ? palette.pillActive(label) : palette.pillIdle(label),
    )
    .join(' ')}`;
};

/** 渲染完整一帧 `redd top` 终端画面 (同时支持实时交互 TUI 与 `--once` 单次报告) */
export const renderRedisTopFrame = (opts: RenderRedisTopOptions): string => {
  const w = Math.max(60, Math.min(120, opts.cols));
  const rule = palette.rule('─'.repeat(w));
  const lines: string[] = [
    ...renderHeaderBlock(opts),
    ...renderGaugesBlock(opts),
    rule,
  ];

  if (opts.isLive) {
    lines.push(fitLine(renderTabsBar(opts.tab, opts.locale), w));
    lines.push('');
    if (opts.tab === 1) lines.push(...renderAclAndPubsubSection(opts));
    else if (opts.tab === 2)
      lines.push(...renderCommandsAndSlowlogSection(opts));
    else lines.push(...renderPersistenceAndKeyspaceSection(opts));
    lines.push('');
    lines.push(rule);
    const footer = t(
      opts.locale,
      '  [1-3] 切换页签   [r] 立即刷新   [p] 暂停/恢复   [q] 退出',
      '  [1-3] Tabs   [r] Refresh   [p] Pause/Resume   [q] Quit',
    );
    lines.push(fitLine(palette.dim(footer), w));
  } else {
    lines.push(...renderAclAndPubsubSection(opts));
    lines.push('');
    lines.push(...renderCommandsAndSlowlogSection(opts));
    lines.push('');
    lines.push(...renderPersistenceAndKeyspaceSection(opts));
    lines.push(rule);
  }

  return `${lines.map((l) => (displayWidth(l) > w ? truncateDisplay(l, w) : l)).join('\n')}\n`;
};
