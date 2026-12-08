/**
 * 真实容器跨大版本端到端集成测试 (`mongo:4.4` -> `mongo:9.0`):
 * - `SCRAM-SHA-1` 专用源账号 (含 `@ : / ? # %` 特殊字符口令) 与 `v: 1` 旧索引 Preflight 硬拦截;
 * - `--strip-deprecated-index-options` 自动重建 `v: 2`、剥离 `background`, 放行跨版本 Warning 并经目标业务账号全量对账;
 * - `mongo:4.4` 原生 `mongodump` 离线归档经 `codd migrate --from-archive --json` 恢复;
 * - 真实本机临时 `sshd` 走 `--from-ssh` 隧道迁移、零口令泄露与临时文件零残留。
 */
import { afterAll, describe, expect, test } from 'bun:test';

import { type ChildProcess, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { MigrateError, generateBundle, migrateDatabase } from './index.ts';
import {
  HAS_REAL_SSHD,
  detectContainerImages,
  detectPodmanSocketUri,
  freePort,
  listCoddMigTempEntries,
  runCmd,
  startEphemeralSshd,
  waitMongo44Ready,
  waitMongoReady,
} from './migrate-e2e-harness.test.ts';
import { killChildGracefully } from './migrate-exec.ts';
import { runMigratePipeline } from './migrate-pipeline.ts';
import { openSshTunnel } from './migrate-tunnel.ts';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const TEMPLATE_ROOT = join(PKG_ROOT, 'template');
const CLI_MJS = resolve(PKG_ROOT, '../codd-cli/bin/codd.mjs');
const CLI_DIST = resolve(PKG_ROOT, '../codd-cli/dist/cli.js');
const SRC_IMG = 'mongo:4.4';
const DST_IMG = 'mongo:9.0';
const WANT_PULL = process.env.CODD_E2E_CONTAINERS === '1';

const CTR_ENV = detectContainerImages({
  images: [SRC_IMG, DST_IMG],
  allowPull: WANT_PULL,
});

interface Provisioned44Env {
  workDir: string;
  manifestPath: string;
  srcCtr: string;
  dstCtr: string;
  srcPort: number;
  scram1User: string;
  scram1Pwd: string;
  rootPassword: string;
  appPassword: string;
}

const seedMongo44Source = (
  bin: string,
  srcCtr: string,
  srcRootPwd: string,
  scram1User: string,
  scram1Pwd: string,
): void => {
  const seedJs = `
    const d = db.getSiblingDB("huso");
    d.createUser({
      user: ${JSON.stringify(scram1User)},
      pwd: ${JSON.stringify(scram1Pwd)},
      mechanisms: ["SCRAM-SHA-1"],
      roles: [{ role: "read", db: "huso" }]
    });
    const invites = d.getCollection("invite codes");
    invites.insertMany([
      { code: "A-1", legacyTag: "t1", createdAt: new Date() },
      { code: "B-2", legacyTag: "t2", createdAt: new Date() }
    ]);
    invites.createIndex({ code: 1 }, { name: "code_unique", unique: true });
    invites.createIndex({ createdAt: 1 }, { name: "expire_ttl", expireAfterSeconds: 3600 });
    invites.createIndex({ legacyTag: 1 }, { name: "legacy_v1_idx", v: 1 });
    invites.createIndex({ code: 1, legacyTag: 1 }, { name: "bg_idx", background: true });
    const notes = d.getCollection("user notes");
    notes.insertMany([{ title: "legacy44", body: "migrating from mongo 4.4 to 9.0" }]);
    notes.createIndex({ title: "text", body: "text" }, { name: "notes_text", weights: { title: 10, body: 1 } });
    const places = d.getCollection("geo_places");
    places.insertOne({ name: "hq", loc: { type: "Point", coordinates: [116.4, 39.9] } });
    places.createIndex({ loc: "2dsphere" }, { name: "loc_2dsphere" });
    d.getCollection("price_usd*1").insertOne({ amount: 44 });
    d.createCollection("capped_log", { capped: true, size: 4096, max: 10 });
    d.getCollection("capped_log").insertOne({ msg: "from44" });
    d.createCollection("validated_items", {
      validator: { $jsonSchema: { bsonType: "object", required: ["sku"] } },
      collation: { locale: "en", strength: 2 }
    });
    d.getCollection("validated_items").insertOne({ sku: "SKU-44" });
    d.createView("active_view", "validated_items", [{ $match: {} }]);
  `;
  expect(
    runCmd(
      bin,
      [
        'exec',
        srcCtr,
        'mongo',
        '--quiet',
        '-u',
        'srcroot',
        '-p',
        srcRootPwd,
        '--authenticationDatabase',
        'admin',
        '--eval',
        seedJs,
      ],
      30_000,
    ).status,
  ).toBe(0);
};

const provisionMongo44And90 = async (
  bin: string,
  containers: string[],
  tempDirs: string[],
): Promise<Provisioned44Env> => {
  if (WANT_PULL) {
    for (const img of [SRC_IMG, DST_IMG]) {
      if (runCmd(bin, ['image', 'inspect', img], 20_000).status !== 0) {
        expect(runCmd(bin, ['pull', img], 240_000).status).toBe(0);
      }
    }
  }
  const workDir = mkdtempSync(join(tmpdir(), 'codd-e2e44-'));
  tempDirs.push(workDir);
  const runId = Date.now().toString(36);
  const srcCtr = `codd-e2e44-src-${runId}`;
  const dstCtr = `codd-e2e44-dst-${runId}`;
  const srcPort = await freePort();
  const dstPort = await freePort();
  const srcRootPwd = 'Root44Pass!1';
  const scram1User = 'scram1user';
  const scram1Pwd = 'L3g@cy:P/w?d#44%1';

  const manifestPath = join(workDir, 'deploy.json');
  writeFileSync(
    manifestPath,
    JSON.stringify({
      mode: 'single',
      name: 'e2e44target',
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
    templateDir: TEMPLATE_ROOT,
  });
  const state = {
    rootUsername: bundle.ephemeralCredentials?.system?.root?.user ?? 'root',
    rootPassword: bundle.ephemeralCredentials?.system?.root?.password ?? '',
    appPasswords: Object.fromEntries(
      (bundle.ephemeralCredentials?.apps ?? []).map((a) => [a.id, a.password]),
    ),
  };

  containers.push(srcCtr, dstCtr);
  expect(
    runCmd(bin, [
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
      SRC_IMG,
    ]).status,
  ).toBe(0);
  expect(
    runCmd(bin, [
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
      DST_IMG,
    ]).status,
  ).toBe(0);

  await waitMongo44Ready(bin, srcCtr, 'srcroot', srcRootPwd);
  await waitMongoReady(
    bin,
    dstCtr,
    27017,
    state.rootUsername,
    state.rootPassword,
  );
  seedMongo44Source(bin, srcCtr, srcRootPwd, scram1User, scram1Pwd);

  expect(
    runCmd(
      bin,
      [
        'exec',
        '-e',
        'HOME=/tmp',
        '-e',
        `U=mongodb://${encodeURIComponent(state.rootUsername)}:${encodeURIComponent(state.rootPassword)}@127.0.0.1:27017/admin?authSource=admin`,
        dstCtr,
        'mongosh',
        '--nodb',
        '--quiet',
        '--eval',
        `new Mongo(process.env.U).getDB("links").createUser({ user: "linksapp", pwd: ${JSON.stringify(state.appPasswords.links!)}, roles: [{ role: "readWrite", db: "links" }] })`,
      ],
      30_000,
    ).status,
  ).toBe(0);

  return {
    workDir,
    manifestPath,
    srcCtr,
    dstCtr,
    srcPort,
    scram1User,
    scram1Pwd,
    rootPassword: state.rootPassword,
    appPassword: state.appPasswords.links!,
  };
};

const verifyNativeArchiveCliRestore = (
  bin: string,
  env: Provisioned44Env,
  tempDirs: string[],
): void => {
  const archivePath = join(env.workDir, 'from44.archive.gz');
  const dump44 = spawnSync(
    bin,
    [
      'exec',
      env.srcCtr,
      'mongodump',
      '-u',
      env.scram1User,
      '-p',
      env.scram1Pwd,
      '--authenticationDatabase',
      'huso',
      '--db=huso',
      '--archive',
      '--gzip',
    ],
    {
      maxBuffer: 64 * 1024 * 1024,
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 60_000,
    },
  );
  expect(dump44.status).toBe(0);
  writeFileSync(archivePath, dump44.stdout);

  if (!existsSync(CLI_MJS) || !existsSync(CLI_DIST)) return;
  const cliHome = mkdtempSync(join(tmpdir(), 'codd-cli44-'));
  tempDirs.push(cliHome);
  const sockUri = detectPodmanSocketUri(bin);
  const cliRun = spawnSync(
    process.execPath,
    [
      CLI_MJS,
      'migrate',
      '--from-archive',
      archivePath,
      '--from-db',
      'huso',
      '--to',
      env.manifestPath,
      '--to-db',
      'links',
      '--drop',
      '--no-index-restore',
      '--yes',
      '--tools-image',
      DST_IMG,
      '--lang',
      'en',
      '--json',
    ],
    {
      encoding: 'utf8',
      env: {
        ...process.env,
        HOME: cliHome,
        USERPROFILE: cliHome,
        APPDATA: join(cliHome, 'AppData', 'Roaming'),
        LOCALAPPDATA: join(cliHome, 'AppData', 'Local'),
        CODD_HOME: join(cliHome, 'codd-data'),
        XDG_CONFIG_HOME: join(cliHome, '.config'),
        XDG_DATA_HOME: join(cliHome, '.local', 'share'),
        ...(sockUri ? { CONTAINER_HOST: sockUri } : {}),
        NO_COLOR: '1',
      },
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 120_000,
    },
  );
  expect(cliRun.status, cliRun.stderr).toBe(0);
  const parsed = JSON.parse(cliRun.stdout) as {
    ok: boolean;
    reconciled: Array<{ ok: boolean }>;
  };
  expect(parsed.ok).toBe(true);
  expect(parsed.reconciled[0]?.ok).toBe(true);
};

describe('真实容器跨大版本迁移 E2E (mongo:4.4 -> mongo:9.0)', () => {
  const containers: string[] = [];
  const tempDirs: string[] = [];
  const activeProcs: ChildProcess[] = [];

  afterAll(async () => {
    for (const p of activeProcs.splice(0)) await killChildGracefully(p);
    if (CTR_ENV) {
      for (const c of containers.splice(0)) {
        runCmd(CTR_ENV.bin, ['rm', '-fv', c], 30_000);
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

  test.skipIf(CTR_ENV === null)(
    'SCRAM-SHA-1 + v:1 拦截与 --strip-deprecated-index-options 重建 + 原生 4.4 离线归档 + 真实 sshd 隧道',
    async () => {
      const bin = CTR_ENV!.bin;
      const tempBefore = new Set(listCoddMigTempEntries());
      const env = await provisionMongo44And90(bin, containers, tempDirs);
      const scramSource = {
        kind: 'uri' as const,
        uri: `mongodb://127.0.0.1:${env.srcPort}/huso`,
        username: env.scram1User,
        password: env.scram1Pwd,
        authSource: 'huso',
      };
      const target = {
        kind: 'codd-manifest' as const,
        manifestPath: env.manifestPath,
        workDir: env.workDir,
      };

      let blockedErr: unknown;
      try {
        await migrateDatabase({
          source: scramSource,
          target,
          mappings: [{ fromDb: 'huso', toDb: 'links' }],
          tools: 'auto',
          toolsImage: DST_IMG,
          minFreeMb: 1,
          locale: 'en',
        });
      } catch (e) {
        blockedErr = e;
      }
      expect(blockedErr).toBeInstanceOf(MigrateError);
      expect((blockedErr as MigrateError).code).toBe('INCOMPATIBLE_INDEX');

      const liveRes = await migrateDatabase({
        source: scramSource,
        target,
        mappings: [{ fromDb: 'huso', toDb: 'links' }],
        stripDeprecatedIndexOptions: true,
        tools: 'auto',
        toolsImage: DST_IMG,
        minFreeMb: 1,
        locale: 'en',
      });
      expect(liveRes.ok).toBe(true);
      expect(liveRes.preflight.sourceVersion?.startsWith('4.4.')).toBe(true);
      expect(liveRes.preflight.targetVersion.startsWith('9.0.')).toBe(true);
      expect(liveRes.crossVersionWarnings.length).toBeGreaterThanOrEqual(1);
      expect(liveRes.reconciled[0]?.ok).toBe(true);
      expect(liveRes.reconciled[0]?.verifiedWithUser).toBe('linksapp');

      const v2Probe = runCmd(
        bin,
        [
          'exec',
          '-e',
          'HOME=/tmp',
          '-e',
          `U=mongodb://linksapp:${encodeURIComponent(env.appPassword)}@127.0.0.1:27017/links?authSource=links`,
          env.dstCtr,
          'mongosh',
          '--nodb',
          '--quiet',
          '--eval',
          'print(JSON.stringify(new Mongo(process.env.U).getDB("links").getCollection("invite codes").getIndexes().map(i => ({name:i.name, v:i.v, bg:i.background}))))',
        ],
        30_000,
      );
      expect(v2Probe.status).toBe(0);
      const idxs = JSON.parse(v2Probe.stdout.trim()) as Array<{
        name: string;
        v: number;
        bg?: boolean;
      }>;
      expect(idxs.find((i) => i.name === 'legacy_v1_idx')?.v).toBe(2);
      expect(idxs.find((i) => i.name === 'bg_idx')?.bg).toBeUndefined();

      verifyNativeArchiveCliRestore(bin, env, tempDirs);

      if (HAS_REAL_SSHD) {
        const sshd = await startEphemeralSshd(env.workDir);
        activeProcs.push(sshd.proc);
        const tunnelRes = await runMigratePipeline(
          {
            source: {
              ...scramSource,
              sshTarget: `ssh -p ${sshd.port} -i ${sshd.clientKey} 127.0.0.1`,
            },
            target,
            mappings: [{ fromDb: 'huso', toDb: 'links' }],
            drop: true,
            stripDeprecatedIndexOptions: true,
            tools: 'auto',
            toolsImage: DST_IMG,
            minFreeMb: 1,
            locale: 'en',
          },
          {
            openTunnel: (opts) =>
              openSshTunnel({ ...opts, sshBinOverride: sshd.sshWrap }),
          },
        );
        expect(tunnelRes.ok).toBe(true);
        expect(tunnelRes.preflight.sourceTunnelUsed).toBe(true);
        expect(tunnelRes.reconciled[0]?.ok).toBe(true);
        const payload = JSON.stringify(tunnelRes);
        expect(payload).not.toContain(env.scram1Pwd);
        expect(payload).not.toContain(env.rootPassword);
      }

      expect(
        listCoddMigTempEntries().filter((n) => !tempBefore.has(n)),
      ).toEqual([]);
    },
    300_000,
  );
});
