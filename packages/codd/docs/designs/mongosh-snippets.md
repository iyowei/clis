# mongosh 常用指令速查

> **状态**: 已定稿 (Accepted)
> **日期**: 2026-11-18
> **决策者**: 沈委
> **父文档**: [通用日常运维、扩容与灾备手册](operations-and-recovery.md)

## 修订记录

| 日期       | 修订                                                                    |
| ---------- | ----------------------------------------------------------------------- |
| 2026-11-18 | 初稿: 汇总容器外直连 `mongosh` 的账号授权、副本集与连通性诊断片段       |
| 2026-11-19 | 补记: 迁入 `clis` 集合仓, 对齐代码块标识与文档元数据规范                |
| 2026-12-13 | 增补生产链路诊断速查: `appName` 连接分布、零命中死索引、慢查与 TTL 核验 |

> 本页为容器外直接执行原始 `mongosh` 的参考片段; 若使用 `codd` 生成器部署的实例, 优先在目标部署目录执行 `make shell`, 并留意默认服务端口为 `27117` (可按 `MONGO_PORT` 调整)。

## 一、账号与角色管理

```js
// 更新用户角色列表
db.updateUser('<admin-user>', {
  roles: [
    { role: 'readWrite', db: '<app_db_1>' },
    { role: 'readWrite', db: '<app_db_2>' },
    { role: 'readWrite', db: 'local' },
    { role: '__system', db: 'admin' },
  ],
});

// 增量授予角色
db.grantRolesToUser('<admin-user>', [{ role: '__system', db: 'admin' }]);

// 同时更新密码与角色
db.updateUser('<app-user>', {
  pwd: '<new-app-password>',
  roles: [
    { role: 'readWrite', db: '<app_db_1>' },
    { role: 'readWrite', db: '<app_db_2>' },
  ],
});

// 检查当前连接账号权限
db.runCommand({ connectionStatus: 1 }).authInfo;
```

## 二、副本集初始化与扩节点

```js
// 手动初始化副本集
rs.initiate({
  _id: 'rs0',
  members: [
    { _id: 0, host: 'node1:27117' },
    { _id: 1, host: 'node2:27117' },
  ],
});

// 追加副本集成员
rs.add('node3:27117');
```

## 三、终端连通性检查

```shell
mongosh --host 127.0.0.1:27117 --eval "db.hello()"
mongosh "mongodb://<admin-user>:<admin-password>@127.0.0.1:27117/admin?authSource=admin&directConnection=true"
```

## 四、生产链路诊断速查 (只读)

> 以下片段建议通过部署目录内 `make shell` 执行, 全程只读零写入, 适用于多业务共享实例的连接池归因、索引瘦身与慢查询治理。

### 1. 连接占比与按 `appName` 分布 (定位连接池超配或漏配 `appName` 的服务)

```js
const st = db.serverStatus();
printjson({
  connections: st.connections,
  wtCacheMiB: {
    current: +(
      st.wiredTiger.cache['bytes currently in the cache'] / 1048576
    ).toFixed(1),
    max: +(st.wiredTiger.cache['maximum bytes configured'] / 1048576).toFixed(
      1,
    ),
  },
});

db.getSiblingDB('admin').aggregate([
  { $currentOp: { allUsers: true, idleConnections: true } },
  { $match: { client: { $exists: true } } },
  {
    $group: { _id: { $ifNull: ['$appName', '(unnamed)'] }, conns: { $sum: 1 } },
  },
  { $sort: { conns: -1 } },
]);
```

### 2. 扫描零命中死索引与索引内存膨胀 (排查写放大与 WiredTiger 缓存挤占)

```js
// 替换目标业务库名, 建议在实例连续运行 7 天以上后执行以避开冷启误判
const targetDb = db.getSiblingDB('<app_db>');
for (const colName of targetDb.getCollectionNames()) {
  if (colName.startsWith('system.')) continue;
  const stats = targetDb.getCollection(colName).stats();
  const dead = targetDb
    .getCollection(colName)
    .aggregate([{ $indexStats: {} }])
    .toArray()
    .filter((idx) => idx.name !== '_id_' && Number(idx.accesses.ops) === 0)
    .map((idx) => idx.name);
  printjson({
    collection: colName,
    docs: stats.count,
    avgObjBytes: Math.round(stats.avgObjSize || 0),
    dataMiB: +(stats.size / 1048576).toFixed(2),
    indexMiB: +(stats.totalIndexSize / 1048576).toFixed(2),
    zeroHitIndexes: dead,
  });
}
```

### 3. 在途慢操作 / `COLLSCAN` 排查与按需终止

```js
// 查看运行超过 1 秒的活跃操作 (重点关注 planSummary: 'COLLSCAN' 与缺失 maxTimeMS)
db.getSiblingDB('admin').aggregate([
  { $currentOp: { allUsers: true, idleConnections: false } },
  { $match: { active: true, secs_running: { $gte: 1 } } },
  {
    $project: {
      opid: 1,
      appName: 1,
      ns: 1,
      op: 1,
      secs_running: 1,
      planSummary: 1,
      command: 1,
    },
  },
]);

// 确认 opid 后按需终止失控查询
// db.killOp(<opid>);
```

### 4. TTL 索引字段类型与 16MB 大文档风险抽检

```js
// MongoDB TTL 索引仅对 BSON Date 生效; 若目标字段落库为 ISO 字符串, TTL 会静默不触发
const targetDb = db.getSiblingDB('<app_db>');
for (const colName of targetDb.getCollectionNames()) {
  if (colName.startsWith('system.')) continue;
  const col = targetDb.getCollection(colName);
  for (const idx of col.getIndexes()) {
    if (typeof idx.expireAfterSeconds === 'number') {
      const field = Object.keys(idx.key)[0];
      const nonDateCount = col.countDocuments({
        [field]: { $exists: true, $not: { $type: 'date' } },
      });
      printjson({
        collection: colName,
        ttlIndex: idx.name,
        field,
        expireAfterSeconds: idx.expireAfterSeconds,
        nonDateDocs: nonDateCount,
      });
    }
  }
}

// 抽样查看指定集合最大的 5 篇文档体积 (逼近 16 MiB 须尽早拆表或限界数组)
db.getSiblingDB('<app_db>')
  .getCollection('<collection>')
  .aggregate([
    { $project: { bytes: { $bsonSize: '$$ROOT' } } },
    { $sort: { bytes: -1 } },
    { $limit: 5 },
  ]);
```
