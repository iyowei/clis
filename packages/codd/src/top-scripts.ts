/**
 * `codd top` 只读 `mongosh --nodb --quiet --file /dev/stdin` 探针脚本文本 (内部模块):
 * - 所有 BSON `Long` / `Timestamp` 均在服务端脚本内归一化为纯 JSON `number` / ISO 字符串;
 * - 所有凭据仅经 `process.env` (`CODD_TOP_URI` 或 `CODD_TOP_PORT`/`USER`/`PASS`) 注入, 绝不出现于命令行参数。
 */

export const MONGO_TOP_SENTINEL = '__CODD_TOP_JSON__';

const CONNECT_PREAMBLE = `
const num = (v) => {
  if (v == null) return 0;
  if (typeof v === 'number') return Number.isFinite(v) ? v : 0;
  if (typeof v === 'bigint') return Number(v);
  if (typeof v.toNumber === 'function') return v.toNumber();
  const parsed = Number(v);
  return Number.isFinite(parsed) ? parsed : 0;
};
const tsSec = (ts) => {
  if (!ts) return 0;
  if (typeof ts.getHighBits === 'function') return ts.getHighBits();
  if (typeof ts.t === 'number') return ts.t;
  if (typeof ts.high === 'number') return ts.high;
  return 0;
};
const buildUri = () => {
  if (process.env.CODD_TOP_URI) return process.env.CODD_TOP_URI;
  const user = encodeURIComponent(process.env.CODD_TOP_USER || 'root');
  const pass = encodeURIComponent(process.env.CODD_TOP_PASS || '');
  const port = process.env.CODD_TOP_PORT || '27117';
  const auth = pass ? user + ':' + pass + '@' : '';
  return 'mongodb://' + auth + '127.0.0.1:' + port + '/admin?authSource=admin&directConnection=true&appName=codd-top&serverSelectionTimeoutMS=5000';
};
const conn = new Mongo(buildUri());
const adm = conn.getDB('admin');
`;

/** 实时轻量采样脚本: serverStatus + $currentOp (appName 分组与慢查询/COLLSCAN) + Oplog 窗口 */
export const MONGO_TOP_TICK_SCRIPT = `${CONNECT_PREAMBLE}
const ss = adm.serverStatus();
const wt = (ss.wiredTiger && ss.wiredTiger.cache) ? ss.wiredTiger.cache : {};

let ticketSource = 'unavailable';
const readBucket = (b) => {
  if (!b) return { out: 0, available: 0, totalTickets: 0, queueLength: 0 };
  const qNorm = b.normalPriority ? num(b.normalPriority.queueLength) : 0;
  const qExempt = b.exempt ? num(b.exempt.queueLength) : 0;
  const qLow = b.lowPriority ? num(b.lowPriority.queueLength) : 0;
  return {
    out: num(b.out),
    available: num(b.available),
    totalTickets: num(b.totalTickets),
    queueLength: qNorm + qExempt + qLow + num(b.queueLength),
  };
};
let readTickets = readBucket(null);
let writeTickets = readBucket(null);
if (ss.queues && ss.queues.execution && ss.queues.execution.read) {
  ticketSource = 'queues.execution';
  readTickets = readBucket(ss.queues.execution.read);
  writeTickets = readBucket(ss.queues.execution.write);
} else if (ss.wiredTiger && ss.wiredTiger.concurrentTransactions && ss.wiredTiger.concurrentTransactions.read) {
  ticketSource = 'wiredTiger.concurrentTransactions';
  readTickets = readBucket(ss.wiredTiger.concurrentTransactions.read);
  writeTickets = readBucket(ss.wiredTiger.concurrentTransactions.write);
}

const gq = (ss.globalLock && ss.globalLock.currentQueue) ? ss.globalLock.currentQueue : {};
const repl = ss.repl || {};
let role = 'standalone';
if (repl.setName) {
  if (repl.isWritablePrimary || repl.ismaster) role = 'PRIMARY';
  else if (repl.secondary) role = 'SECONDARY';
  else if (repl.arbiterOnly) role = 'ARBITER';
  else role = 'REPLICA';
}

const oplog = { available: false, usedBytes: 0, maxBytes: 0, windowSeconds: 0 };
try {
  const localDb = conn.getDB('local');
  const opColl = localDb.getCollection('oplog.rs');
  const st = opColl.stats(1);
  if (st && st.ok) {
    const firstDoc = opColl.find({}, { ts: 1 }).sort({ $natural: 1 }).limit(1).toArray()[0];
    const lastDoc = opColl.find({}, { ts: 1 }).sort({ $natural: -1 }).limit(1).toArray()[0];
    const firstS = firstDoc ? tsSec(firstDoc.ts) : 0;
    const lastS = lastDoc ? tsSec(lastDoc.ts) : 0;
    oplog.available = true;
    oplog.usedBytes = num(st.size);
    oplog.maxBytes = num(st.maxSize);
    oplog.windowSeconds = firstS > 0 && lastS >= firstS ? (lastS - firstS) : 0;
    if (firstS > 0) oplog.firstTs = new Date(firstS * 1000).toISOString();
    if (lastS > 0) oplog.lastTs = new Date(lastS * 1000).toISOString();
  }
} catch (_err) {
  // standalone without oplog
}

const appMap = new Map();
const slowOps = [];
try {
  const ops = adm.aggregate([
    { $currentOp: { allUsers: true, idleConnections: true, idleSessions: false, localOps: true } },
  ]).toArray();
  for (const op of ops) {
    // 仅统计真实外部客户端连接 (含 op.client IP:port); 排除服务端内部后台线程 (FTDC/TTLMonitor/OplogApplier 等)
    if (!op.client) continue;
    const rawApp = (op.appName || (op.clientMetadata && op.clientMetadata.application && op.clientMetadata.application.name) || '').trim();
    const appName = rawApp || '<unnamed>';
    let entry = appMap.get(appName);
    if (!entry) {
      entry = { appName, total: 0, active: 0, idle: 0, users: new Set() };
      appMap.set(appName, entry);
    }
    entry.total += 1;
    if (op.active) entry.active += 1;
    else entry.idle += 1;
    if (Array.isArray(op.effectiveUsers)) {
      for (const u of op.effectiveUsers) {
        if (u && u.user) entry.users.add(String(u.user));
      }
    }
    const cmd = op.command || {};
    const isSelfCurrentOp = appName === 'codd-top' && Array.isArray(cmd.pipeline) && cmd.pipeline[0] && cmd.pipeline[0].$currentOp;
    const isSdamAwaitHello = Boolean((cmd.hello || cmd.isMaster || cmd.ismaster) && (cmd.maxAwaitTimeMS || cmd.topologyVersion));
    const isOplogTailable = op.ns === 'local.oplog.rs' && (op.op === 'getmore' || Boolean(cmd.getMore));
    if (op.active && !isSelfCurrentOp && !isSdamAwaitHello && !isOplogTailable) {
      const plan = typeof op.planSummary === 'string' ? op.planSummary : '';
      const isCollscan = plan.includes('COLLSCAN');
      const secsRunning = num(op.secs_running);
      const microsecsRunning = num(op.microsecs_running);
      if (secsRunning >= 1 || microsecsRunning >= 50000 || isCollscan || Boolean(op.waitingForLock)) {
        slowOps.push({
          opid: String(op.opid != null ? op.opid : ''),
          appName,
          ns: String(op.ns || ''),
          op: String(op.op || ''),
          secsRunning,
          microsecsRunning,
          planSummary: plan,
          isCollscan,
          waitingForLock: Boolean(op.waitingForLock),
          desc: String(op.desc || ''),
        });
      }
    }
  }
} catch (_err) {
  // insufficient privilege for $currentOp; degrade gracefully
}

slowOps.sort((a, b) => (b.microsecsRunning - a.microsecsRunning));
const apps = Array.from(appMap.values()).map((e) => ({
  appName: e.appName,
  total: e.total,
  active: e.active,
  idle: e.idle,
  users: Array.from(e.users).sort(),
}));

const lat = ss.opLatencies || {};
const readLat = (k) => ({ latencyMicros: num(lat[k] && lat[k].latency), ops: num(lat[k] && lat[k].ops) });
const oc = ss.opcounters || {};
const cn = ss.connections || {};

const payload = {
  version: String(ss.version || ''),
  host: String(ss.host || ''),
  uptimeSec: num(ss.uptime),
  pid: num(ss.pid),
  ...(repl.setName ? { rsName: String(repl.setName) } : {}),
  role,
  connections: {
    current: num(cn.current),
    available: num(cn.available),
    active: num(cn.active),
    totalCreated: num(cn.totalCreated),
  },
  wiredTiger: {
    usedBytes: num(wt['bytes currently in the cache']),
    maxBytes: num(wt['maximum bytes configured']),
    dirtyBytes: num(wt['tracked dirty bytes in the cache']),
    modifiedEvicted: num(wt['modified pages evicted']),
    unmodifiedEvicted: num(wt['unmodified pages evicted']),
    appThreadEvicted: num(wt['pages evicted by application threads']),
    pagesRead: num(wt['pages read into cache']),
    pagesWritten: num(wt['pages written from cache']),
  },
  tickets: {
    source: ticketSource,
    read: readTickets,
    write: writeTickets,
    globalLockQueue: { total: num(gq.total), readers: num(gq.readers), writers: num(gq.writers) },
  },
  oplog,
  opcounters: {
    insert: num(oc.insert),
    query: num(oc.query),
    update: num(oc.update),
    delete: num(oc.delete),
    getmore: num(oc.getmore),
    command: num(oc.command),
  },
  opLatencies: {
    reads: readLat('reads'),
    writes: readLat('writes'),
    commands: readLat('commands'),
  },
  apps,
  slowOps: slowOps.slice(0, 20),
};
print('${MONGO_TOP_SENTINEL}' + JSON.stringify(payload));
`;

/** 低频按库 $indexStats 零命中死索引与索引膨胀扫描脚本 */
export const MONGO_TOP_INDEX_SCRIPT = `${CONNECT_PREAMBLE}
const SYSTEM_DBS = new Set(['admin', 'local', 'config']);
const listed = adm.runCommand({ listDatabases: 1, nameOnly: true });
const dbNames = ((listed && listed.databases) || [])
  .map((d) => String(d.name || ''))
  .filter((name) => name && !SYSTEM_DBS.has(name))
  .sort();

const databases = [];
for (const dbName of dbNames) {
  const targetDb = conn.getDB(dbName);
  const st = targetDb.stats(1);
  const infos = targetDb.getCollectionInfos({ type: 'collection' });
  let indexesTotal = 0;
  const deadIndexes = [];
  for (const info of infos) {
    const cname = String(info.name || '');
    if (!cname || cname.startsWith('system.')) continue;
    const coll = targetDb.getCollection(cname);
    const metaMap = new Map();
    try {
      for (const idx of coll.getIndexes()) {
        metaMap.set(String(idx.name), {
          unique: Boolean(idx.unique),
          ttl: idx.expireAfterSeconds !== undefined,
          partial: idx.partialFilterExpression !== undefined,
          keySpec: JSON.stringify(idx.key || {}),
        });
      }
    } catch (_err) {
      // ignore
    }
    let sizeMap = {};
    let collCount = undefined;
    try {
      const cst = coll.stats(1);
      if (cst && cst.indexSizes && typeof cst.indexSizes === 'object') {
        sizeMap = cst.indexSizes;
      }
      if (cst && cst.count !== undefined) {
        collCount = num(cst.count);
      }
    } catch (_err) {
      // ignore
    }
    try {
      const statsArr = coll.aggregate([{ $indexStats: {} }]).toArray();
      indexesTotal += statsArr.length;
      for (const item of statsArr) {
        const idxName = String(item.name || '');
        const ops = num(item.accesses && item.accesses.ops);
        if (idxName !== '_id_' && ops === 0) {
          const meta = metaMap.get(idxName) || { unique: false, ttl: false, partial: false, keySpec: JSON.stringify(item.key || {}) };
          const sinceRaw = item.accesses && item.accesses.since;
          const since = sinceRaw ? new Date(sinceRaw).toISOString() : undefined;
          const sz = sizeMap[idxName] !== undefined ? num(sizeMap[idxName]) : undefined;
          deadIndexes.push({
            db: dbName,
            collection: cname,
            name: idxName,
            keySpec: meta.keySpec,
            ops: 0,
            ...(since ? { since } : {}),
            ...(sz !== undefined ? { sizeBytes: sz } : {}),
            ...(collCount !== undefined ? { collectionObjects: collCount } : {}),
            unique: meta.unique,
            ttl: meta.ttl,
            partial: meta.partial,
          });
        }
      }
    } catch (_err) {
      // ignore view or restricted collection
    }
  }
  databases.push({
    db: dbName,
    collections: num(st.collections),
    objects: num(st.objects),
    dataSizeBytes: num(st.dataSize),
    storageSizeBytes: num(st.storageSize),
    indexSizeBytes: num(st.indexSize),
    indexesTotal,
    deadIndexes,
  });
}
print('${MONGO_TOP_SENTINEL}' + JSON.stringify({ databases }));
`;
