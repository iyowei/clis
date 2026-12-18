/**
 * `codd top` 实时运行告警规则 (纯函数, 支持中英双语零 CJK)。
 */
import { type CoddLocale, loc } from './locale.ts';
import type { MongoTopSnapshot } from './top-types.ts';

const GUI_CLIENT_RE = /compass|studio\s*3t|nosqlbooster|datagrip|robo\s*3t/i;

export const buildMongoTopWarnings = (opts: {
  snapshot: Omit<MongoTopSnapshot, 'warnings'>;
  locale?: CoddLocale;
}): string[] => {
  const { snapshot: s, locale } = opts;
  const warnings: string[] = [];
  if (s.connections.usedPct >= 85) {
    warnings.push(
      loc(
        locale,
        `连接池水位偏高: ${s.connections.current}/${s.connections.total} (${s.connections.usedPct}%)`,
        `High connection usage: ${s.connections.current}/${s.connections.total} (${s.connections.usedPct}%)`,
      ),
    );
  }
  if (s.wiredTiger.usedPct >= 80) {
    warnings.push(
      loc(
        locale,
        `WiredTiger 缓存使用率达 ${s.wiredTiger.usedPct}%, 临近驱逐阈值 (80%)`,
        `WiredTiger cache utilization at ${s.wiredTiger.usedPct}% (near 80% eviction threshold)`,
      ),
    );
  }
  if (s.wiredTiger.dirtyPct >= 5) {
    warnings.push(
      loc(
        locale,
        `WiredTiger 脏页率达 ${s.wiredTiger.dirtyPct}% (超过 5% 触发后台驱逐, 20% 将阻塞应用线程)`,
        `WiredTiger dirty cache at ${s.wiredTiger.dirtyPct}% (>5% triggers eviction; 20% stalls app threads)`,
      ),
    );
  }
  if (s.wiredTiger.appThreadEvictedPerSec > 0) {
    warnings.push(
      loc(
        locale,
        `应用线程被迫参与 WiredTiger 缓存驱逐 (${s.wiredTiger.appThreadEvictedPerSec} pages/s)`,
        `Application threads evicting WiredTiger pages (${s.wiredTiger.appThreadEvictedPerSec} pages/s)`,
      ),
    );
  }
  const ticketQ = s.tickets.read.queueLength + s.tickets.write.queueLength;
  if (ticketQ > 0 || s.tickets.globalLockQueue.total > 0) {
    warnings.push(
      loc(
        locale,
        `检测到并发排队: tickets 排队 ${ticketQ}, globalLock 排队 ${s.tickets.globalLockQueue.total}`,
        `Concurrency queueing detected: ticket queue=${ticketQ}, globalLock queue=${s.tickets.globalLockQueue.total}`,
      ),
    );
  }
  for (const app of s.apps) {
    if (app.budgetStatus === 'over') {
      if (GUI_CLIENT_RE.test(app.appName)) {
        warnings.push(
          loc(
            locale,
            `运维工具 '${app.appName}' 占用 ${app.total}/${app.budgetMaxSockets} 连接 (建议在连接串追加 ?maxPoolSize=4&maxIdleTimeMS=60000 或关闭闲置连接)`,
            `Admin client '${app.appName}' holds ${app.total}/${app.budgetMaxSockets} conns (add ?maxPoolSize=4&maxIdleTimeMS=60000 or close idle tabs)`,
          ),
        );
      } else {
        warnings.push(
          loc(
            locale,
            `应用 '${app.appName}' 连接数超预算: ${app.total} > ${app.budgetMaxSockets} (建议 maxPoolSize <= ${app.budgetMaxPoolSize})`,
            `App '${app.appName}' exceeds pool budget: ${app.total} > ${app.budgetMaxSockets} (recommended maxPoolSize <= ${app.budgetMaxPoolSize})`,
          ),
        );
      }
    }
    if (app.isUnnamed && app.total > 0) {
      warnings.push(
        loc(
          locale,
          `存在 ${app.total} 条未设置 appName 的连接 (<unnamed>), 请在连接串添加 appName 以便归因`,
          `${app.total} connection(s) have no appName (<unnamed>); set appName in URI for attribution`,
        ),
      );
    }
  }
  const collscans = s.slowOps.filter((op) => op.isCollscan);
  if (collscans.length > 0) {
    warnings.push(
      loc(
        locale,
        `检测到 ${collscans.length} 条活跃全表扫描 (COLLSCAN): ${collscans[0]!.ns}`,
        `${collscans.length} active COLLSCAN operation(s) detected: ${collscans[0]!.ns}`,
      ),
    );
  }
  if (s.indexAudit && s.indexAudit.actionableDeadIndexes > 0) {
    warnings.push(
      loc(
        locale,
        `$indexStats 检出 ${s.indexAudit.actionableDeadIndexes} 个连续 >=7 天零命中疑似死索引 (已自动排除 _id_、TTL、唯一约束及 <100 文档小集合)`,
        `$indexStats found ${s.indexAudit.actionableDeadIndexes} zero-hit candidate index(es) observed >=7d (excluding _id_, TTL, unique & tiny <100-doc collections)`,
      ),
    );
  }
  return warnings;
};
