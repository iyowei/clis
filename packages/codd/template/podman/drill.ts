/**
 * 零污染恢复演练: 在工具容器内部基于 0700 私有目录 Unix Domain Socket 拉起独立临时沙箱 mongod,
 * 将备份归档恢复至沙箱实例后逐表统计文档数与索引数, 并通过只读 backup 账号与线上库比对索引结构。
 * 全程零 TCP 端口占用/暴露, 对线上生产库零写入, 零 oplog 膨胀, 零 WiredTiger 缓存冲刷。
 *
 * 用法: bun run drill.ts [备份文件名 | weekly/备份文件名]   不带参数则按全部已配置业务库各自抽最新备份演练
 */
import { type ChildProcess, spawn } from 'node:child_process';
import { rmSync } from 'node:fs';
import { mkdir, readFile, rm } from 'node:fs/promises';
import { join } from 'node:path';

import type { MongoClient } from 'mongodb';

import {
  BACKUP_DIR,
  FatalError,
  buildDrillDbName,
  buildMongoUri,
  getConfiguredApps,
  listBackups,
  log,
  main,
  needAlnum,
  registerSignalCleanup,
  resolveBackupArchivePath,
  run,
  t,
  verifyGzip,
} from './lib';

const sleep = (ms: number): Promise<void> =>
  new Promise((resolve) => setTimeout(resolve, ms));

/** 探测容器或宿主机剩余可用内存 (MiB), 小于 512 MiB 时提示 OOM 风险 (读失败返回 null 不阻塞演练) */
const warnIfLowMemory = async (): Promise<void> => {
  try {
    const info = await readFile('/proc/meminfo', 'utf8');
    const m = /^MemAvailable:\s+(\d+)\s+kB$/m.exec(info);
    if (!m) return;
    const availMb = Math.floor(Number(m[1]) / 1024);
    if (availMb > 0 && availMb < 512) {
      log(
        t(
          `警告: 当前宿主机可用内存仅 ${availMb} MiB (< 512 MiB), 与线上 mongod 同机拉起沙箱演练可能触发 OOM, 建议在低负载时段执行或先升配内存`,
          `Warning: only ${availMb} MiB host memory available (< 512 MiB); starting a sandbox mongod alongside live mongod may trigger OOM — run during low traffic or add RAM`,
        ),
      );
    }
  } catch {
    // 非 Linux 环境忽略
  }
};

const buildSocketUri = (sockPath: string): string =>
  `mongodb://${encodeURIComponent(sockPath)}/?directConnection=true`;

const startSandboxMongod = async (
  dbPath: string,
  sockPath: string,
  sandboxUri: string,
  MongoClientCtor: typeof MongoClient,
  onSpawn?: (proc: ChildProcess) => void,
): Promise<ChildProcess> => {
  await mkdir(dbPath, { recursive: true, mode: 0o700 });
  const stderrChunks: string[] = [];
  let spawnErr: Error | null = null;
  const proc = spawn(
    'mongod',
    [
      '--dbpath',
      dbPath,
      '--bind_ip',
      sockPath,
      '--noauth',
      '--wiredTigerCacheSizeGB',
      '0.25',
      '--quiet',
    ],
    { stdio: ['ignore', 'ignore', 'pipe'] },
  );
  onSpawn?.(proc);
  proc.once('error', (err: Error) => {
    spawnErr = err;
  });
  proc.stderr?.on('data', (chunk: Buffer) => {
    if (stderrChunks.length < 20) stderrChunks.push(chunk.toString('utf8'));
  });

  const probe = new MongoClientCtor(sandboxUri, {
    serverSelectionTimeoutMS: 500,
    connectTimeoutMS: 500,
  });
  try {
    for (let i = 0; i < 60; i += 1) {
      if (spawnErr !== null) {
        throw new FatalError(
          t(
            `演练沙箱 mongod 启动失败: ${spawnErr.message}`,
            `Failed to start drill sandbox mongod: ${spawnErr.message}`,
          ),
        );
      }
      if (proc.exitCode !== null || proc.signalCode !== null) {
        const detail =
          proc.exitCode !== null
            ? `code=${proc.exitCode}`
            : `signal=${proc.signalCode}`;
        throw new FatalError(
          t(
            `演练沙箱 mongod 异常退出 (${detail}): ${stderrChunks.join('')}`,
            `Drill sandbox mongod exited unexpectedly (${detail}): ${stderrChunks.join('')}`,
          ),
        );
      }
      try {
        await probe.connect();
        await probe.db('admin').command({ ping: 1 });
        return proc;
      } catch {
        await sleep(250);
      }
    }
    throw new FatalError(
      t(
        '演练沙箱 mongod 在 15s 内未就绪',
        'Drill sandbox mongod did not become ready within 15s',
      ),
    );
  } catch (err) {
    await stopSandboxMongod(proc);
    throw err;
  } finally {
    await probe.close().catch(() => undefined);
  }
};

const stopSandboxMongod = async (
  proc: ChildProcess | undefined,
): Promise<void> => {
  if (
    !proc ||
    proc.pid === undefined ||
    proc.exitCode !== null ||
    proc.signalCode !== null
  ) {
    return;
  }
  await new Promise<void>((resolve) => {
    let settled = false;
    let killTimer: ReturnType<typeof setTimeout> | undefined;
    const done = (): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (killTimer !== undefined) clearTimeout(killTimer);
      proc.off('exit', done);
      resolve();
    };
    const timer = setTimeout(() => {
      try {
        proc.kill('SIGKILL');
      } catch {
        // 进程已退出时忽略
      }
      // SIGKILL 后短等进程退出再返回, 防止与 rm(sandboxDir) 产生竞态
      killTimer = setTimeout(done, 1000);
    }, 5000);
    proc.once('exit', done);
    try {
      if (!proc.kill('SIGTERM')) {
        done();
      }
    } catch {
      done();
    }
  });
};

const drillOneArchive = async (
  sandboxClient: MongoClient,
  liveClient: MongoClient,
  sandboxUri: string,
  file: string,
  relPath: string,
  targetDb: string,
): Promise<void> => {
  await verifyGzip(file);

  const drillDb = buildDrillDbName(targetDb);
  try {
    log(
      t(
        `演练备份 ${relPath} -> 隔离沙箱 ${drillDb} (校验目标: ${targetDb})`,
        `Drilling backup ${relPath} -> sandbox ${drillDb} (verifying against ${targetDb})`,
      ),
    );
    await run('mongorestore', [
      `--uri=${sandboxUri}`,
      `--archive=${file}`,
      '--gzip',
      `--nsInclude=${targetDb}.*`,
      `--nsFrom=${targetDb}.$col$`,
      `--nsTo=${drillDb}.$col$`,
      '--quiet',
    ]);

    const drill = sandboxClient.db(drillDb);
    const live = liveClient.db(targetDb);
    // 仅统计实体集合, 跳过视图 (view) 与 system.* 内部集合防 indexes() 报错
    const cols = (await drill.listCollections({ type: 'collection' }).toArray())
      .map((c) => c.name)
      .filter((colName) => !colName.startsWith('system.'))
      .sort();
    if (cols.length === 0) {
      throw new FatalError(
        t(
          `恢复 ${relPath} 后没有任何集合 (目标库: ${targetDb})`,
          `No collections found after restoring ${relPath} (target database: ${targetDb})`,
        ),
      );
    }

    log(
      t(
        `恢复结果 [${targetDb}] (集合: 文档数, 沙箱索引数 / 线上索引数)`,
        `Restore verification [${targetDb}] (collection: docs, sandbox indexes / live indexes)`,
      ),
    );
    let total = 0;
    const mismatched: string[] = [];
    const liveIndexErrors: string[] = [];
    for (const c of cols) {
      const docs = await drill.collection(c).countDocuments({});
      const idx = (await drill.collection(c).indexes()).length;
      let liveIdx: number | null = null;
      let missingOnLive = false;
      try {
        liveIdx = (await live.collection(c).indexes()).length;
      } catch (err) {
        const codeName =
          typeof err === 'object' && err !== null && 'codeName' in err
            ? String((err as { codeName?: unknown }).codeName)
            : '';
        if (codeName === 'NamespaceNotFound') {
          missingOnLive = true;
          log(
            t(
              `  [提示] 线上库 ${targetDb} 已不存在集合 ${c}, 跳过索引数量比对`,
              `  [info] Collection ${c} no longer exists on live database ${targetDb}; skipping index count comparison`,
            ),
          );
        } else {
          const detail = err instanceof Error ? err.message : String(err);
          log(
            t(
              `  [警告] 读取线上集合 ${targetDb}.${c} 索引失败: ${detail}`,
              `  [warn] Failed to read indexes for live collection ${targetDb}.${c}: ${detail}`,
            ),
          );
          liveIndexErrors.push(`${c} (${detail})`);
        }
      }
      total += docs;
      if (liveIdx !== null && liveIdx !== idx) mismatched.push(c);
      let liveSummary = String(liveIdx);
      if (missingOnLive) liveSummary = t('线上无此集合', 'missing on live');
      else if (liveIdx === null) liveSummary = t('读取失败', 'read failed');
      log(
        t(
          `  ${c}: ${docs} 文档, ${idx} 索引 / ${liveSummary}`,
          `  ${c}: ${docs} docs, ${idx} indexes / ${liveSummary}`,
        ),
      );
    }
    if (liveIndexErrors.length > 0) {
      throw new FatalError(
        t(
          `读取线上索引失败 [${targetDb}]: ${liveIndexErrors.join('; ')}`,
          `Failed to read live indexes [${targetDb}]: ${liveIndexErrors.join('; ')}`,
        ),
      );
    }
    if (mismatched.length > 0) {
      throw new FatalError(
        t(
          `索引数量与线上不一致 [${targetDb}]: ${mismatched.join(', ')}`,
          `Index count mismatch vs live [${targetDb}]: ${mismatched.join(', ')}`,
        ),
      );
    }
    log(
      t(
        `恢复演练通过 [${targetDb}], 共 ${cols.length} 个集合, ${total} 条文档 (线上零写入)`,
        `Restore drill passed [${targetDb}]: ${cols.length} collections, ${total} docs (zero live writes)`,
      ),
    );
  } finally {
    await sandboxClient
      .db(drillDb)
      .dropDatabase()
      .catch(() => undefined);
  }
};

main(async () => {
  const arg = process.argv[2];
  if (arg === '--help' || arg === '-h') {
    console.log(
      t(
        '用法: bun run drill.ts [备份文件名 | weekly/备份文件名]   (不带参数则按全部已配置业务库各自抽最新备份演练)',
        'Usage: bun run drill.ts [backup-filename | weekly/backup-filename]   (omit argument to drill the latest backup for every configured database)',
      ),
    );
    return;
  }

  const backupUser = needAlnum('MONGO_BACKUP_USER');
  const backupPassword = needAlnum('MONGO_BACKUP_PASSWORD');
  const apps = getConfiguredApps();

  const targets: Array<{ file: string; relPath: string; db: string }> = [];

  if (arg) {
    targets.push(await resolveBackupArchivePath(arg));
  } else {
    for (const app of apps) {
      const latestRoot = (await listBackups(BACKUP_DIR, app.db))[0];
      if (latestRoot) {
        targets.push({
          file: join(BACKUP_DIR, latestRoot),
          relPath: latestRoot,
          db: app.db,
        });
        continue;
      }
      const latestWeekly = (
        await listBackups(join(BACKUP_DIR, 'weekly'), app.db).catch(() => [])
      )[0];
      if (!latestWeekly) {
        throw new FatalError(
          t(
            `找不到业务库 ${app.db} 的可用备份文件`,
            `No usable backup archive found for database ${app.db}`,
          ),
        );
      }
      targets.push({
        file: join(BACKUP_DIR, 'weekly', latestWeekly),
        relPath: `weekly/${latestWeekly}`,
        db: app.db,
      });
    }
  }

  const { MongoClient: MongoClientCtor } = await import('mongodb');
  const sandboxDir = `/tmp/codd-drill-${process.pid}-${Date.now()}`;
  const sandboxDbPath = join(sandboxDir, 'db');
  const sandboxSockPath = join(sandboxDir, 'drill.sock');
  const sandboxUri = buildSocketUri(sandboxSockPath);
  let sandboxProc: ChildProcess | undefined;
  const sandboxClient = new MongoClientCtor(sandboxUri);
  const liveClient = new MongoClientCtor(
    buildMongoUri(backupUser, backupPassword, 'secondaryPreferred'),
  );
  const unregisterSandboxCleanup = registerSignalCleanup(async () => {
    if (
      sandboxProc &&
      sandboxProc.pid !== undefined &&
      sandboxProc.exitCode === null &&
      sandboxProc.signalCode === null
    ) {
      try {
        sandboxProc.kill('SIGTERM');
      } catch {
        // 进程已退出时忽略
      }
      await Promise.race([
        new Promise<void>((resolve) => {
          if (
            sandboxProc!.exitCode !== null ||
            sandboxProc!.signalCode !== null
          ) {
            resolve();
            return;
          }
          sandboxProc!.once('exit', () => resolve());
        }),
        sleep(180),
      ]);
      if (sandboxProc.exitCode === null && sandboxProc.signalCode === null) {
        try {
          sandboxProc.kill('SIGKILL');
        } catch {
          // 进程已退出时忽略
        }
        await Promise.race([
          new Promise<void>((resolve) => {
            if (
              sandboxProc!.exitCode !== null ||
              sandboxProc!.signalCode !== null
            ) {
              resolve();
              return;
            }
            sandboxProc!.once('exit', () => resolve());
          }),
          sleep(120),
        ]);
      }
    }
    try {
      rmSync(sandboxDir, { recursive: true, force: true });
    } catch {
      // 忽略已移除或竞争清理中的临时目录
    }
  });

  try {
    await warnIfLowMemory();
    await mkdir(sandboxDir, { recursive: true, mode: 0o700 });
    log(
      t(
        `启动容器内隔离沙箱 mongod (Unix Socket: ${sandboxSockPath}, 内存上限 0.25GB)...`,
        `Starting isolated sandbox mongod (Unix socket: ${sandboxSockPath}, 0.25GB cache limit)...`,
      ),
    );
    sandboxProc = await startSandboxMongod(
      sandboxDbPath,
      sandboxSockPath,
      sandboxUri,
      MongoClientCtor,
      (proc) => {
        sandboxProc = proc;
      },
    );
    await sandboxClient.connect();
    await liveClient.connect();
    for (const target of targets) {
      await drillOneArchive(
        sandboxClient,
        liveClient,
        sandboxUri,
        target.file,
        target.relPath,
        target.db,
      );
    }
  } finally {
    unregisterSandboxCleanup();
    await sandboxClient.close().catch(() => undefined);
    await liveClient.close().catch(() => undefined);
    await stopSandboxMongod(sandboxProc);
    await rm(sandboxDir, { recursive: true, force: true }).catch(
      () => undefined,
    );
    log(
      t(
        '已销毁隔离沙箱 mongod 与临时数据目录',
        'Destroyed isolated sandbox mongod and temporary data directory',
      ),
    );
  }
});
