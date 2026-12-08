/**
 * 真实容器跨大版本端到端集成测试 (`mongo:7.0` -> `mongo:9.0` 改库名迁移):
 * 覆盖含空格集合名 (`invite codes` / `user notes`)、唯一索引、文本索引、TTL 索引、
 * 目标 `codd` 清单与 `.codd-state/` 业务账号权限验真、非空默认拒绝、`--stream --drop` 与临时文件零残留。
 *
 * 运行方式:
 * - 默认离线单测/CI 环境未启动容器守护进程或无缓存镜像时自动跳过 (`test.skipIf`);
 * - 显式传入 `CODD_E2E_CONTAINERS=1` 且本地 Podman/Docker 运行中时自动拉取镜像并执行全量实测。
 */
import { afterAll, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { MigrateError, generateBundle, migrateDatabase } from './index.ts';
import { resolveContainerBinary } from './migrate-exec.ts';

const SOURCE_TEMPLATE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../template',
);

const SOURCE_IMAGE = process.env.CODD_E2E_SOURCE_IMAGE?.trim() || 'mongo:7.0';
const TARGET_IMAGE = process.env.CODD_E2E_TARGET_IMAGE?.trim() || 'mongo:9.0';
const WANT_PULL = process.env.CODD_E2E_CONTAINERS === '1';

const detectContainerEnv = (): {
  runtime: 'podman' | 'docker';
  bin: string;
  ready: boolean;
} | null => {
  const found = resolveContainerBinary();
  if (!found) return null;
  const info = spawnSync(found.bin, ['info'], {
    stdio: 'ignore',
    timeout: 20_000,
  });
  if (info.status !== 0) return null;
  const hasImg = (img: string): boolean =>
    spawnSync(found.bin, ['image', 'inspect', img], {
      stdio: 'ignore',
      timeout: 20_000,
    }).status === 0;
  return {
    ...found,
    ready: (hasImg(SOURCE_IMAGE) && hasImg(TARGET_IMAGE)) || WANT_PULL,
  };
};

const CONTAINER_ENV = detectContainerEnv();
const CAN_RUN_E2E = CONTAINER_ENV !== null && CONTAINER_ENV.ready;

const freePort = (): Promise<number> =>
  new Promise((resolvePort, reject) => {
    const srv = createServer();
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      if (!addr || typeof addr === 'string') {
        srv.close();
        reject(new Error('port alloc failed'));
        return;
      }
      const p = addr.port;
      srv.close((err) => (err ? reject(err) : resolvePort(p)));
    });
  });

const runCtr = (bin: string, args: readonly string[], timeout = 120_000) =>
  spawnSync(bin, args, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout,
  });

const waitMongoReady = async (
  bin: string,
  containerName: string,
  rootUser: string,
  rootPwd: string,
): Promise<void> => {
  const deadline = Date.now() + 90_000;
  while (Date.now() < deadline) {
    const ping = spawnSync(
      bin,
      [
        'exec',
        '-e',
        `CODD_E2E_URI=mongodb://${encodeURIComponent(rootUser)}:${encodeURIComponent(rootPwd)}@127.0.0.1:27017/admin?authSource=admin`,
        containerName,
        'mongosh',
        '--nodb',
        '--quiet',
        '--eval',
        'const c = new Mongo(process.env.CODD_E2E_URI); const r = c.getDB("admin").runCommand({ ping: 1 }); if (!r.ok) quit(1);',
      ],
      { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], timeout: 20_000 },
    );
    if (ping.status === 0) return;
    await new Promise<void>((r) => setTimeout(r, 1000));
  }
  throw new Error(`MongoDB container ${containerName} did not become ready`);
};

const execMongoshInContainer = (
  bin: string,
  containerName: string,
  uri: string,
  script: string,
): void => {
  const res = spawnSync(
    bin,
    [
      'exec',
      '-e',
      `CODD_E2E_URI=${uri}`,
      containerName,
      'mongosh',
      '--nodb',
      '--quiet',
      '--eval',
      script,
    ],
    { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], timeout: 30_000 },
  );
  if (res.status !== 0) {
    throw new Error(
      `mongosh exec failed in ${containerName}: ${res.stderr || res.stdout}`,
    );
  }
};

const listCoddMigTempEntries = (): string[] =>
  readdirSync(tmpdir()).filter(
    (name) =>
      name.startsWith('codd-mig-') || name.startsWith('codd-migrate-stage-'),
  );

const provisionContainersAndSeed = async (
  bin: string,
  activeContainers: string[],
  tempDirs: string[],
) => {
  if (WANT_PULL) {
    for (const img of [SOURCE_IMAGE, TARGET_IMAGE]) {
      if (runCtr(bin, ['image', 'inspect', img], 20_000).status !== 0) {
        const pulled = runCtr(bin, ['pull', img], 240_000);
        expect(pulled.status, pulled.stderr).toBe(0);
      }
    }
  }
  const runId = Date.now().toString(36);
  const srcCtr = `codd-e2e-src-${runId}`;
  const dstCtr = `codd-e2e-dst-${runId}`;
  const srcPort = await freePort();
  const dstPort = await freePort();
  const srcRootPwd = 'SrcRootP@ss#70';
  const workDir = mkdtempSync(join(tmpdir(), 'codd-e2e-work-'));
  tempDirs.push(workDir);

  const manifestPath = join(workDir, 'deploy.json');
  writeFileSync(
    manifestPath,
    JSON.stringify({
      mode: 'single',
      name: 'e2etarget',
      port: dstPort,
      hostPort: dstPort,
      hardware: { cpuCores: 2, memoryGb: 2, diskGb: 32 },
      apps: [{ db: 'links', user: 'linksapp' }],
      nodes: [{ os: 'linux', backupDir: '/var/backups/mongo' }],
    }),
  );
  const bundle = generateBundle({
    workDir,
    globalStateDir: join(workDir, 'state'),
    manifestPath: 'deploy.json',
    templateDir: SOURCE_TEMPLATE_ROOT,
  });
  const state = {
    rootUsername: bundle.ephemeralCredentials?.system?.root?.user ?? 'root',
    rootPassword: bundle.ephemeralCredentials?.system?.root?.password ?? '',
    appPasswords: Object.fromEntries(
      (bundle.ephemeralCredentials?.apps ?? []).map((a) => [a.id, a.password]),
    ),
  };

  activeContainers.push(srcCtr, dstCtr);
  const startSrc = runCtr(bin, [
    'run',
    '-d',
    '--name',
    srcCtr,
    '-p',
    `127.0.0.1:${srcPort}:27017`,
    '-e',
    'MONGO_INITDB_ROOT_USERNAME=srcroot',
    '-e',
    `MONGO_INITDB_ROOT_PASSWORD=${srcRootPwd}`,
    SOURCE_IMAGE,
  ]);
  expect(startSrc.status, startSrc.stderr).toBe(0);

  const startDst = runCtr(bin, [
    'run',
    '-d',
    '--name',
    dstCtr,
    '-p',
    `127.0.0.1:${dstPort}:27017`,
    '-e',
    `MONGO_INITDB_ROOT_USERNAME=${state.rootUsername}`,
    '-e',
    `MONGO_INITDB_ROOT_PASSWORD=${state.rootPassword}`,
    TARGET_IMAGE,
  ]);
  expect(startDst.status, startDst.stderr).toBe(0);

  await waitMongoReady(bin, srcCtr, 'srcroot', srcRootPwd);
  await waitMongoReady(bin, dstCtr, state.rootUsername, state.rootPassword);

  const dstInternalUri = `mongodb://${encodeURIComponent(state.rootUsername)}:${encodeURIComponent(state.rootPassword)}@127.0.0.1:27017/admin?authSource=admin`;
  execMongoshInContainer(
    bin,
    dstCtr,
    dstInternalUri,
    `const c = new Mongo(process.env.CODD_E2E_URI); c.getDB("links").createUser({ user: "linksapp", pwd: ${JSON.stringify(state.appPasswords.links!)}, roles: [{ role: "readWrite", db: "links" }] });`,
  );

  const srcInternalUri = `mongodb://srcroot:${encodeURIComponent(srcRootPwd)}@127.0.0.1:27017/admin?authSource=admin`;
  execMongoshInContainer(
    bin,
    srcCtr,
    srcInternalUri,
    `
    const c = new Mongo(process.env.CODD_E2E_URI);
    const db = c.getDB("huso");
    const invites = db.getCollection("invite codes");
    invites.insertMany([
      { code: "ALPHA-1", createdAt: new Date() },
      { code: "BETA-2", createdAt: new Date() },
      { code: "GAMMA-3", createdAt: new Date() }
    ]);
    invites.createIndex({ code: 1 }, { name: "code_unique", unique: true });
    invites.createIndex({ createdAt: 1 }, { name: "expire_ttl", expireAfterSeconds: 86400 });
    const notes = db.getCollection("user notes");
    notes.insertMany([
      { kind: "a", title: "hello", body: "mongodb cross version migration" },
      { kind: "b", title: "codd", body: "safe rename huso to links" }
    ]);
    notes.createIndex({ kind: 1, title: "text", body: "text" }, { name: "body_text", weights: { title: 10, body: 2 } });
    db.getCollection("price_usd*1").insertOne({ amount: 99 });
    db.createCollection("capped_log", { capped: true, size: 4096, max: 10 });
    db.getCollection("capped_log").insertOne({ msg: "boot" });
    db.createCollection("validated_items", {
      validator: { $jsonSchema: { bsonType: "object", required: ["sku"] } },
      collation: { locale: "en", strength: 2 }
    });
    db.getCollection("validated_items").insertOne({ sku: "SKU-1", createdAt: new Date("2026-01-01T00:00:00Z"), meta: { title: "alpha" } });
    db.getCollection("validated_items").createIndex({ sku: 1 }, { name: "sku_idx", partialFilterExpression: { createdAt: { $gte: new Date("2025-01-01T00:00:00Z") } } });
    db.getCollection("validated_items").createIndex({ "meta.title": "text" }, { name: "coll_simple_text", collation: { locale: "simple" } });
    db.createCollection("metrics_ts", { timeseries: { timeField: "ts", metaField: "meta" } });
    db.getCollection("metrics_ts").insertOne({ ts: new Date(), meta: "m1", val: 42 });
    db.getCollection("metrics_ts").createIndex({ ts: 1 }, { name: "explicit_ts_only" });
    db.createCollection("clustered_events", { clusteredIndex: { key: { _id: 1 }, unique: true, name: "custom_cluster_id" } });
    db.getCollection("clustered_events").insertOne({ _id: 1, kind: "boot" });
    db.createView("active_view", "validated_items", [{ $match: {} }]);
    `,
  );

  return { srcPort, srcRootPwd, workDir, manifestPath };
};

describe('真实容器跨大版本端到端迁移 (mongo:7.0 -> mongo:9.0)', () => {
  const activeContainers: string[] = [];
  const tempDirs: string[] = [];

  afterAll(() => {
    if (CONTAINER_ENV) {
      for (const name of activeContainers.splice(0)) {
        runCtr(CONTAINER_ENV.bin, ['rm', '-f', name], 30_000);
      }
    }
    for (const d of tempDirs.splice(0)) {
      rmSync(d, {
        recursive: true,
        force: true,
        maxRetries: 5,
        retryDelay: 50,
      });
    }
  }, 60_000);

  test.skipIf(!CAN_RUN_E2E)(
    '改库名迁移 (huso -> links): 含空格集合、唯一/文本/TTL 索引、业务账号权限验真、非空拒绝、--stream --drop 与零残留',
    async () => {
      const { srcPort, srcRootPwd, workDir, manifestPath } =
        await provisionContainersAndSeed(
          CONTAINER_ENV!.bin,
          activeContainers,
          tempDirs,
        );
      const base = {
        source: {
          kind: 'uri' as const,
          uri: `mongodb://127.0.0.1:${srcPort}/huso`,
          username: 'srcroot',
          password: srcRootPwd,
          authSource: 'admin',
        },
        target: { kind: 'codd-manifest' as const, manifestPath, workDir },
        mappings: [{ fromDb: 'huso', toDb: 'links' }],
        tools: 'auto' as const,
        toolsImage: TARGET_IMAGE,
        minFreeMb: 1,
        locale: 'en' as const,
      };
      const tempBefore = new Set(listCoddMigTempEntries());

      // 1. Dry-run 体检零写入 + 验证真实 MongoDB 元数据风险全检出 (Validator / Capped / Collation / View / Time-Series)
      const dryRes = await migrateDatabase({ ...base, dryRun: true });
      expect(dryRes.ok).toBe(true);
      expect(dryRes.dryRun).toBe(true);
      expect(dryRes.preflight.crossMajorVersion).toBe(true);
      expect(dryRes.preflight.sourceVersion?.startsWith('7.0.')).toBe(true);
      expect(dryRes.preflight.targetVersion.startsWith('9.0.')).toBe(true);
      expect(dryRes.preflight.targetExistingCollections.links).toEqual([]);
      const riskCodes = new Set(dryRes.preflight.risks.map((r) => r.code));
      expect(riskCodes.has('COLLECTION_VALIDATOR')).toBe(true);
      expect(riskCodes.has('COLLECTION_CAPPED')).toBe(true);
      expect(riskCodes.has('COLLECTION_COLLATION')).toBe(true);
      expect(riskCodes.has('COLLECTION_VIEW')).toBe(true);
      expect(riskCodes.has('COLLECTION_TIMESERIES')).toBe(true);

      // 2. 正式落盘归档 5 阶段迁移 (huso -> links)
      const res = await migrateDatabase(base);
      expect(res.ok).toBe(true);
      const rec = res.reconciled[0]!;
      expect(rec.ok).toBe(true);
      expect(rec.verifiedWithUser).toBe('linksapp');
      expect(rec.verifiedWithAuthSource).toBe('links');

      const invitesRec = rec.collections.find(
        (c) => c.collection === 'invite codes',
      );
      expect(invitesRec?.actualDocs).toBe(3);
      expect(invitesRec?.actualIndexNames).toEqual([
        '_id_',
        'code_unique',
        'expire_ttl',
      ]);
      const notesRec = rec.collections.find(
        (c) => c.collection === 'user notes',
      );
      expect(notesRec?.actualDocs).toBe(2);
      expect(notesRec?.actualIndexNames).toEqual(['_id_', 'body_text']);
      const starRec = rec.collections.find(
        (c) => c.collection === 'price_usd*1',
      );
      expect(starRec?.actualDocs).toBe(1);
      const tsRec = rec.collections.find((c) => c.collection === 'metrics_ts');
      expect(tsRec?.actualDocs).toBe(1);
      const viewRec = rec.collections.find(
        (c) => c.collection === 'active_view',
      );
      expect(viewRec?.type).toBe('view');

      // 3. 临时归档与凭据零残留
      if (res.transfers[0]?.localArchivePath) {
        expect(existsSync(res.transfers[0].localArchivePath)).toBe(false);
      }
      expect(
        listCoddMigTempEntries().filter((e) => !tempBefore.has(e)),
      ).toEqual([]);

      // 4. 目标非空默认拒写
      let nonEmptyErr: unknown;
      try {
        await migrateDatabase(base);
      } catch (e) {
        nonEmptyErr = e;
      }
      expect(nonEmptyErr).toBeInstanceOf(MigrateError);
      expect((nonEmptyErr as MigrateError).code).toBe('TARGET_NOT_EMPTY');

      // 5. 流式 --stream + --drop 覆写同名集合且再次业务账号验真通过
      const streamRes = await migrateDatabase({
        ...base,
        stream: true,
        drop: true,
      });
      expect(streamRes.ok).toBe(true);
      expect(streamRes.transfers[0]!.mode).toBe('stream');
      expect(streamRes.reconciled[0]!.ok).toBe(true);

      // 6. --no-index-restore 在含 Time-Series 集合下对账不误报 + --strip-deprecated-index-options 真实容器重建文本/唯一/TTL/Collation 索引并跳过隐式 Time-Series 索引 + --include 精确集合过滤迁移
      const noIdxRes = await migrateDatabase({
        ...base,
        drop: true,
        noIndexRestore: true,
      });
      expect(noIdxRes.ok).toBe(true);
      expect(noIdxRes.reconciled[0]!.ok).toBe(true);

      const stripRes = await migrateDatabase({
        ...base,
        drop: true,
        stripDeprecatedIndexOptions: true,
      });
      expect(stripRes.ok).toBe(true);
      const stripRec = stripRes.reconciled[0]!;
      expect(stripRec.ok).toBe(true);
      expect(
        stripRec.collections.find((c) => c.collection === 'user notes')
          ?.actualIndexNames,
      ).toEqual(['_id_', 'body_text']);
      expect(
        stripRec.collections.find((c) => c.collection === 'invite codes')
          ?.actualIndexNames,
      ).toEqual(['_id_', 'code_unique', 'expire_ttl']);
      expect(
        stripRec.collections.find((c) => c.collection === 'validated_items')
          ?.actualIndexNames,
      ).toEqual(['_id_', 'coll_simple_text', 'sku_idx']);
      expect(
        stripRec.collections.find((c) => c.collection === 'metrics_ts')
          ?.actualIndexNames,
      ).toEqual(['explicit_ts_only', 'meta_1_ts_1']);
      expect(
        stripRec.collections.find((c) => c.collection === 'clustered_events')
          ?.actualIndexNames,
      ).toEqual(['custom_cluster_id']);

      const filteredRes = await migrateDatabase({
        ...base,
        drop: true,
        include: ['invite codes', 'price_usd*1'],
      });
      expect(filteredRes.ok).toBe(true);
      expect(
        filteredRes.reconciled[0]!.collections.map((c) => c.collection).sort(),
      ).toEqual(['invite codes', 'price_usd*1']);

      expect(
        listCoddMigTempEntries().filter((e) => !tempBefore.has(e)),
      ).toEqual([]);
    },
    300_000,
  );
});
