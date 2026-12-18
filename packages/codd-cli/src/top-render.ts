/**
 * `codd top` 纯终端帧渲染引擎 (零副作用, 严格尊重 `NO_COLOR` 与双语零 CJK):
 * 涵盖顶部资源仪表条、WiredTiger 缓存/脏页/驱逐、Ticket 排队、Oplog 窗口、读写 QPS/延迟,
 * 以及 3 大实战视图: [1] 应用连接预算对照、[2] 慢查询/COLLSCAN、[3] 按库死索引与索引膨胀。
 */
import { type Locale, sanitizeCliText, t } from '@iyowei/cli-i18n';
import type {
  MongoAppBudgetStatus,
  MongoIndexAuditSnapshot,
  MongoTopSnapshot,
} from '@iyowei/codd';

import {
  displayWidth,
  padEndDisplay,
  palette,
  truncateDisplay,
} from './ui/ansi.ts';

export interface RenderMongoTopOptions {
  snapshot: MongoTopSnapshot;
  tab: 1 | 2 | 3;
  paused: boolean;
  intervalSec: number;
  locale: Locale;
  cols: number;
  isLive: boolean;
  indexScanning?: boolean;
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

const renderBudgetBadge = (status: MongoAppBudgetStatus): string => {
  if (status === 'over') return palette.red('OVER', true);
  if (status === 'warn') return palette.amber('WARN', true);
  if (status === 'ok') return palette.green('OK', true);
  return palette.dim('--');
};

const fitLine = (line: string, cols: number): string =>
  truncateDisplay(line, Math.max(40, cols));

/** 剥除服务端/客户端可控文本中的 ANSI/OSC/C0/C1/BiDi 控制序列, 防止终端转义注入 */
const safeField = (raw = ''): string => sanitizeCliText(raw);

const renderHeaderBlock = (opts: RenderMongoTopOptions): string[] => {
  const { snapshot: s, locale, cols, paused, intervalSec, isLive } = opts;
  const w = Math.max(60, Math.min(120, cols));
  const rule = palette.rule('─'.repeat(w));
  let modeBadge = palette.subtleBadge('SNAPSHOT');
  if (isLive) {
    modeBadge = paused
      ? palette.amber('[PAUSED]', true)
      : palette.badge('LIVE');
  }
  const role = safeField(s.server.role);
  const rsName = safeField(s.server.rsName);
  const rsTag = rsName ? `${rsName}/${role}` : role;
  const head =
    `  ${palette.title('codd top')} ${modeBadge}  ` +
    `${palette.mono(safeField(s.target.deployId))} ${palette.dim(`(${safeField(s.target.hostLabel)})`)}  ` +
    `${palette.muted(`MongoDB ${safeField(s.server.version)} · ${rsTag} · up ${formatDuration(s.server.uptimeSec)}`)}`;
  const meta =
    `  ${palette.dim(t(locale, '采样时间', 'Sampled'))} ${palette.muted(s.collectedAt.slice(11, 19))}  ` +
    `${palette.dim(t(locale, '耗时', 'RTT'))} ${palette.muted(`${s.durationMs}ms`)}` +
    (isLive
      ? `  ${palette.dim(t(locale, '刷新', 'Every'))} ${palette.muted(`${intervalSec}s`)}`
      : '');
  const lines = [fitLine(head, w), fitLine(meta, w), rule];
  if (opts.lastError) {
    const errText = safeField(opts.lastError);
    lines.push(fitLine(`  ${palette.red(`! ${errText}`, true)}`, w));
  }
  return lines;
};

const renderGaugesBlock = (opts: RenderMongoTopOptions): string[] => {
  const { snapshot: s, locale, cols } = opts;
  const w = Math.max(60, Math.min(120, cols));
  const barW = w >= 92 ? 18 : 12;

  const connLabel = padEndDisplay(
    palette.title(t(locale, '连接池', 'Conns')),
    10,
  );
  const connLine =
    `  ${connLabel} [${renderMeterBar(s.connections.usedPct, barW, 70, 85)}] ` +
    `${palette.title(`${s.connections.current}/${s.connections.total}`)} ` +
    `(${s.connections.usedPct.toFixed(1)}%)  ` +
    `${palette.muted(t(locale, `活跃 ${s.connections.active} · 余量 ${s.connections.available}`, `active ${s.connections.active} · avail ${s.connections.available}`))}`;

  const wtLabel = padEndDisplay(palette.title('WT Cache'), 10);
  const wtEvict =
    s.wiredTiger.appThreadEvictedPerSec > 0
      ? palette.red(`app ${s.wiredTiger.appThreadEvictedPerSec}/s`, true)
      : palette.dim(`app ${s.wiredTiger.appThreadEvictedPerSec}/s`);
  const wtLine =
    `  ${wtLabel} [${renderMeterBar(s.wiredTiger.usedPct, barW, 75, 85)}] ` +
    `${palette.title(`${formatBytes(s.wiredTiger.usedBytes)} / ${formatBytes(s.wiredTiger.maxBytes)}`)} ` +
    `(${s.wiredTiger.usedPct.toFixed(1)}%)  ` +
    `${palette.muted(`dirty ${s.wiredTiger.dirtyPct.toFixed(2)}%`)} · ` +
    `${palette.dim(`evict mod ${s.wiredTiger.modifiedEvictedPerSec}/s unmod ${s.wiredTiger.unmodifiedEvictedPerSec}/s `)}${wtEvict}`;

  const tktLabel = padEndDisplay(palette.title('Tickets'), 10);
  const rT = s.tickets.read;
  const wT = s.tickets.write;
  const gQ = s.tickets.globalLockQueue;
  const tktLine =
    `  ${tktLabel} ` +
    `${palette.muted(`R ${rT.out}/${rT.totalTickets} (q:${rT.queueLength})`)}  ` +
    `${palette.muted(`W ${wT.out}/${wT.totalTickets} (q:${wT.queueLength})`)}  ` +
    `${palette.dim(`globalLock q:${gQ.total} (R:${gQ.readers} W:${gQ.writers})`)}`;

  const oplLabel = padEndDisplay(palette.title('Oplog'), 10);
  const oplLine = s.oplog.available
    ? `  ${oplLabel} ${palette.title(formatDuration(s.oplog.windowSeconds))} ` +
      `${palette.muted(t(locale, '回溯窗口', 'window'))} · ` +
      `${palette.muted(`${formatBytes(s.oplog.usedBytes)} / ${formatBytes(s.oplog.maxBytes)} (${s.oplog.usedPct.toFixed(1)}%)`)}`
    : `  ${oplLabel} ${palette.dim(t(locale, '未启用副本集 Oplog', 'N/A (no oplog.rs)'))}`;

  const qpsLabel = padEndDisplay(palette.title('QPS / Lat'), 10);
  const o = s.ops;
  const qpsPart = o.isDelta
    ? `${palette.title(`${o.totalPerSec.toFixed(1)}/s`)} ${palette.muted(`(Q:${o.queryPerSec} I:${o.insertPerSec} U:${o.updatePerSec} D:${o.deletePerSec} C:${o.commandPerSec})`)}`
    : palette.dim(
        t(
          locale,
          '首帧基线 (下帧显示实时 QPS)',
          'baseline tick (delta QPS on next tick)',
        ),
      );
  const latPart = palette.muted(
    `Lat R:${o.readLatencyMs}ms W:${o.writeLatencyMs}ms C:${o.commandLatencyMs}ms`,
  );
  const qpsLine = `  ${qpsLabel} ${qpsPart}  ·  ${latPart}`;

  const lines = [connLine, wtLine, tktLine, oplLine, qpsLine].map((l) =>
    fitLine(l, w),
  );
  if (s.warnings.length > 0) {
    lines.push('');
    for (const warn of s.warnings.slice(0, 3)) {
      const warnText = safeField(warn);
      lines.push(
        fitLine(`  ${palette.amber('!', true)} ${palette.amber(warnText)}`, w),
      );
    }
  }
  return lines;
};

const renderAppsSection = (opts: RenderMongoTopOptions): string[] => {
  const { snapshot: s, locale, cols } = opts;
  const w = Math.max(60, Math.min(120, cols));
  const lines: string[] = [];
  const b = s.appBudget;
  const budgetNote = b
    ? t(
        locale,
        `codd 预算: 单应用建议 maxPoolSize <= ${b.recommendedMaxPoolSize} (含 ${b.sdamConnectionsPerApp} SDAM 上限 ${b.maxSocketsPerApp} 连接 · ${b.appCount} 库共享 ${b.maxIncomingConnections}, 预留 ${b.reservedSystemConnections})`,
        `codd budget: maxPoolSize <= ${b.recommendedMaxPoolSize}/app (<= ${b.maxSocketsPerApp} sockets incl. ${b.sdamConnectionsPerApp} SDAM; ${b.appCount} apps / ${b.maxIncomingConnections}, ${b.reservedSystemConnections} reserved)`,
      )
    : t(
        locale,
        '未绑定清单硬件配方, 跳过单应用预算阈值对比',
        'No manifest sizing attached; skipping per-app budget comparison',
      );
  lines.push(
    fitLine(
      `  ${palette.blue(t(locale, '应用连接分布 ($currentOp)', 'App Connections ($currentOp)'), true)}`,
      w,
    ),
  );
  lines.push(fitLine(`  ${palette.dim(budgetNote)}`, w));

  const hdr =
    `  ${padEndDisplay(palette.dim('APP NAME'), 24)} ` +
    `${padEndDisplay(palette.dim('CONNS'), 16)} ` +
    `${padEndDisplay(palette.dim('ACT/IDLE'), 10)} ` +
    `${padEndDisplay(palette.dim('BUDGET'), 13)} ` +
    `${padEndDisplay(palette.dim('STATUS'), 8)} ` +
    `${palette.dim('USERS')}`;
  lines.push(fitLine(hdr, w));

  if (s.apps.length === 0) {
    lines.push(
      `  ${palette.dim(t(locale, '(暂无活跃客户端连接)', '(no client connections reported)'))}`,
    );
    return lines;
  }

  for (const app of s.apps.slice(0, 14)) {
    const rawName = app.isSelfProbe ? `${app.appName} (self)` : app.appName;
    let styledName = palette.primary(safeField(rawName));
    if (app.isUnnamed) styledName = palette.amber(safeField(rawName), true);
    else if (app.isSelfProbe) styledName = palette.dim(safeField(rawName));
    const barPct =
      app.budgetUsedPct ??
      (s.connections.total > 0 ? (app.total / s.connections.total) * 100 : 0);
    const connsCell = `${padEndDisplay(String(app.total), 4)} ${renderMeterBar(barPct, 8, 80, 100)}`;
    const actIdle = `${app.active}/${app.idle}`;
    const budgetCell =
      app.budgetMaxSockets !== undefined
        ? `${app.total}/${app.budgetMaxSockets} (${Math.round(app.budgetUsedPct ?? 0)}%)`
        : '--';
    const statusCell = app.isSelfProbe
      ? palette.dim('SELF')
      : renderBudgetBadge(app.budgetStatus);
    const users = app.users.map((u) => safeField(u)).join(',') || '-';
    const row =
      `  ${padEndDisplay(truncateDisplay(styledName, 24), 24)} ` +
      `${padEndDisplay(connsCell, 16)} ` +
      `${padEndDisplay(palette.muted(actIdle), 10)} ` +
      `${padEndDisplay(palette.muted(budgetCell), 13)} ` +
      `${padEndDisplay(statusCell, 8)} ` +
      `${palette.dim(users)}`;
    lines.push(fitLine(row, w));
  }
  return lines;
};

const renderSlowOpsSection = (opts: RenderMongoTopOptions): string[] => {
  const { snapshot: s, locale, cols } = opts;
  const w = Math.max(60, Math.min(120, cols));
  const lines: string[] = [
    fitLine(
      `  ${palette.blue(t(locale, '活跃慢查询与全表扫描 ($currentOp)', 'Active Slow Ops & COLLSCAN ($currentOp)'), true)}`,
      w,
    ),
  ];
  if (s.slowOps.length === 0) {
    lines.push(
      fitLine(
        `  ${palette.green('✓', true)} ${palette.muted(t(locale, '当前无活跃慢操作 (>=50ms) 或 COLLSCAN', 'No active slow operations (>=50ms) or COLLSCAN'))}`,
        w,
      ),
    );
    return lines;
  }
  const hdr =
    `  ${padEndDisplay(palette.dim('DURATION'), 10)} ` +
    `${padEndDisplay(palette.dim('APP'), 18)} ` +
    `${padEndDisplay(palette.dim('OP'), 9)} ` +
    `${padEndDisplay(palette.dim('NAMESPACE'), 24)} ` +
    `${palette.dim('PLAN / LOCK')}`;
  lines.push(fitLine(hdr, w));
  for (const op of s.slowOps.slice(0, 12)) {
    const dur =
      op.secsRunning >= 1
        ? `${op.secsRunning}s`
        : `${Math.round(op.microsecsRunning / 1000)}ms`;
    const planText = op.isCollscan
      ? palette.red(safeField(op.planSummary) || 'COLLSCAN', true)
      : palette.muted(safeField(op.planSummary) || '-');
    const lockTag = op.waitingForLock ? ` ${palette.amber('[LOCK]')}` : '';
    const row =
      `  ${padEndDisplay(palette.amber(dur, true), 10)} ` +
      `${padEndDisplay(truncateDisplay(palette.primary(safeField(op.appName)), 18), 18)} ` +
      `${padEndDisplay(palette.mono(safeField(op.op)), 9)} ` +
      `${padEndDisplay(truncateDisplay(palette.muted(safeField(op.ns)), 24), 24)} ` +
      `${planText}${lockTag}`;
    lines.push(fitLine(row, w));
  }
  return lines;
};

const renderIndexAuditSection = (
  audit: MongoIndexAuditSnapshot | undefined,
  opts: RenderMongoTopOptions,
): string[] => {
  const { locale, cols, indexScanning } = opts;
  const w = Math.max(60, Math.min(120, cols));
  const lines: string[] = [
    fitLine(
      `  ${palette.blue(t(locale, '按库索引膨胀与零命中死索引 ($indexStats)', 'Databases, Index Bloat & Zero-Hit Indexes ($indexStats)'), true)}`,
      w,
    ),
  ];
  if (indexScanning) {
    lines.push(
      fitLine(
        `  ${palette.amber('…')} ${palette.muted(t(locale, '正在扫描各库 $indexStats 与 dbStats...', 'Scanning $indexStats and dbStats across databases...'))}`,
        w,
      ),
    );
  }
  if (!audit) {
    lines.push(
      fitLine(
        `  ${palette.dim(t(locale, '尚未执行索引扫描 (按 i 立即扫描, 或使用 --include-indexes)', "No index audit yet (press 'i' to scan now, or pass --include-indexes)"))}`,
        w,
      ),
    );
    return lines;
  }

  const ratioTone =
    audit.overallIndexToDataRatio > 1.5
      ? palette.amber(`${audit.overallIndexToDataRatio.toFixed(2)}x`, true)
      : palette.green(`${audit.overallIndexToDataRatio.toFixed(2)}x`, true);
  const deadTone =
    audit.actionableDeadIndexes > 0
      ? palette.amber(String(audit.actionableDeadIndexes), true)
      : palette.green('0', true);
  lines.push(
    fitLine(
      `  ${palette.muted(t(locale, '总计', 'Total'))} ${audit.totalDatabases} DB · ` +
        `${formatBytes(audit.totalDataBytes)} data · ${formatBytes(audit.totalIndexBytes)} idx · ` +
        `idx/data ${ratioTone} · ${t(locale, '疑似死索引', 'candidates')} ${deadTone}` +
        `${palette.dim(` / ${audit.totalDeadIndexes} (${t(locale, '唯一/TTL', 'struct')}:${audit.structuralZeroHitIndexes} ${t(locale, '观察期', 'fresh')}:${audit.freshZeroHitIndexes}) (${audit.scannedAt.slice(11, 19)}, ${audit.durationMs}ms)`)}`,
      w,
    ),
  );

  const dbHdr =
    `  ${padEndDisplay(palette.dim('DATABASE'), 16)} ` +
    `${padEndDisplay(palette.dim('COLLS'), 6)} ` +
    `${padEndDisplay(palette.dim('DATA'), 11)} ` +
    `${padEndDisplay(palette.dim('INDEX'), 11)} ` +
    `${padEndDisplay(palette.dim('IDX/DATA'), 9)} ` +
    `${padEndDisplay(palette.dim('INDEXES'), 8)} ` +
    `${palette.dim('0-HIT')}`;
  lines.push(fitLine(dbHdr, w));

  for (const db of audit.databases.slice(0, 10)) {
    const rText = `${db.indexToDataRatio.toFixed(2)}x`;
    const rStyled =
      db.indexToDataRatio > 1.5
        ? palette.amber(rText, true)
        : palette.muted(rText);
    const dText = `${db.actionableDeadIndexCount}/${db.deadIndexCount}`;
    let dStyled = palette.green('0');
    if (db.actionableDeadIndexCount > 0) dStyled = palette.amber(dText, true);
    else if (db.deadIndexCount > 0) dStyled = palette.dim(dText);
    const row =
      `  ${padEndDisplay(truncateDisplay(palette.primary(safeField(db.db)), 16), 16)} ` +
      `${padEndDisplay(palette.muted(String(db.collections)), 6)} ` +
      `${padEndDisplay(palette.muted(formatBytes(db.dataSizeBytes)), 11)} ` +
      `${padEndDisplay(palette.muted(formatBytes(db.indexSizeBytes)), 11)} ` +
      `${padEndDisplay(rStyled, 9)} ` +
      `${padEndDisplay(palette.muted(String(db.indexesTotal)), 8)} ` +
      `${dStyled}`;
    lines.push(fitLine(row, w));
  }

  const allDead = audit.databases.flatMap((d) => d.deadIndexes);
  if (allDead.length > 0) {
    lines.push('');
    lines.push(
      fitLine(
        `  ${palette.dim(t(locale, '零命中索引列表 (已排除 _id_, 删前请核对 TTL/唯一约束与低频后台任务):', 'Zero-hit indexes (_id_ excluded; verify TTL/unique/cold jobs before dropping):'))}`,
        w,
      ),
    );
    for (const idx of allDead.slice(0, 12)) {
      const tags: string[] = [];
      if (idx.unique) tags.push('UNIQUE');
      if (idx.ttl) tags.push('TTL');
      if (idx.partial) tags.push('PARTIAL');
      if (idx.classification === 'fresh') {
        let freshTag = 'OBS<7d';
        if (idx.collectionObjects === 0) freshTag = 'EMPTY';
        else if (
          idx.collectionObjects !== undefined &&
          idx.collectionObjects < 100
        ) {
          freshTag = 'TINY';
        }
        tags.push(freshTag);
      } else if (tags.length === 0) {
        tags.push('CANDIDATE');
      }
      const isCand = idx.classification === 'candidate';
      const bullet = isCand ? palette.amber('•') : palette.dim('•');
      const tagStr = isCand
        ? palette.amber(`[${tags.join(',')}]`)
        : palette.dim(`[${tags.join(',')}]`);
      const sizeStr =
        idx.sizeBytes !== undefined ? formatBytes(idx.sizeBytes) : '-';
      const row =
        `    ${bullet} ${palette.primary(`${safeField(idx.db)}.${safeField(idx.collection)}`)} ` +
        `${palette.mono(safeField(idx.name))} ${palette.dim(sizeStr)} ${tagStr}`;
      lines.push(fitLine(row, w));
    }
    if (allDead.length > 12) {
      lines.push(
        fitLine(
          `    ${palette.dim(t(locale, `... 另有 ${allDead.length - 12} 个零命中索引 (--json 查看全量)`, `... +${allDead.length - 12} more zero-hit indexes (use --json for full list)`))}`,
          w,
        ),
      );
    }
  }
  return lines;
};

const renderTabsBar = (tab: 1 | 2 | 3, locale: Locale): string => {
  const labels: Array<[1 | 2 | 3, string]> = [
    [1, t(locale, '1 应用连接预算', '1 Apps & Budget')],
    [2, t(locale, '2 慢查询/COLLSCAN', '2 Slow Ops')],
    [3, t(locale, '3 死索引与膨胀', '3 Indexes')],
  ];
  const pills = labels.map(([id, label]) =>
    id === tab ? palette.pillActive(label) : palette.pillIdle(label),
  );
  return `  ${pills.join(' ')}`;
};

/** 渲染完整一帧 `codd top` 终端画面 (同时支持实时交互 TUI 与 `--once` 单次报告) */
export const renderMongoTopFrame = (opts: RenderMongoTopOptions): string => {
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
    if (opts.tab === 1) lines.push(...renderAppsSection(opts));
    else if (opts.tab === 2) lines.push(...renderSlowOpsSection(opts));
    else lines.push(...renderIndexAuditSection(opts.snapshot.indexAudit, opts));
    lines.push('');
    lines.push(rule);
    const footer = t(
      opts.locale,
      '  [1-3] 切换页签   [i] 扫描索引   [r] 立即刷新   [p] 暂停/恢复   [q] 退出',
      '  [1-3] Tabs   [i] Scan Indexes   [r] Refresh   [p] Pause/Resume   [q] Quit',
    );
    lines.push(fitLine(palette.dim(footer), w));
  } else {
    lines.push(...renderAppsSection(opts));
    if (opts.snapshot.slowOps.length > 0) {
      lines.push('');
      lines.push(...renderSlowOpsSection(opts));
    }
    if (opts.snapshot.indexAudit) {
      lines.push('');
      lines.push(...renderIndexAuditSection(opts.snapshot.indexAudit, opts));
    }
    lines.push(rule);
  }

  return `${lines.map((l) => (displayWidth(l) > w ? truncateDisplay(l, w) : l)).join('\n')}\n`;
};
