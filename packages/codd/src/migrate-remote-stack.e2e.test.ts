/**
 * 真实 `codd` Podman 部署栈 + `remote-codd-container` + `--post-backup` 端到端集成测试:
 * - 在隔离临时目录用 `generateBundle()` 渲染完整 `codd` 单机栈, 启动真实 `mongo` + `init.js` + 构建真实 `mongo-tools` 镜像;
 * - 经本机临时 `sshd` 实测 Flow 1 (`--from-archive` SHA-256 传包 + 远端 ESM 容器恢复 + 业务账号对账)、
 *   Flow 2 (远端直导 `mongo:7.0 -> mongo:9.0` + 跨版本 Warning 放行) 与 Flow 3 (`--post-backup` 触发真实 `make backup`)。
 */
import { afterAll, describe, expect, test } from 'bun:test';

import { type ChildProcess, spawnSync } from 'node:child_process';
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { generateBundle } from './index.ts';
import {
  HAS_REAL_SSHD,
  detectContainerImages,
  freePort,
  parseDotEnvFile,
  runCmd,
  startEphemeralSshd,
  waitMongoReady,
} from './migrate-e2e-harness.test.ts';
import { killChildGracefully, resolveAbsoluteBinary } from './migrate-exec.ts';
import {
  type MigratePipelineDeps,
  runMigratePipeline,
} from './migrate-pipeline.ts';
import { tryCreateRemoteCoddContainerBackend } from './migrate-remote-tools.ts';

const TEMPLATE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../template',
);
const SRC_IMG = 'mongo:7.0';
const DST_IMG = 'mongo:9.0';
const BUN_IMG = 'oven/bun:1.4.5-slim';

const HAS_MAKE =
  resolveAbsoluteBinary(
    'make',
    [
      '/Library/Developer/CommandLineTools/usr/bin/make',
      '/opt/homebrew/bin/gmake',
      '/usr/local/bin/make',
    ],
    process.platform,
  ) !== null;

const PODMAN_ENV =
  HAS_REAL_SSHD && HAS_MAKE
    ? detectContainerImages({
        images: [SRC_IMG, DST_IMG, BUN_IMG],
        requirePodman: true,
      })
    : null;

interface StackResources {
  bin: string;
  containers: string[];
  networks: string[];
  volumes: string[];
  images: string[];
  tempDirs: string[];
  procs: ChildProcess[];
}

const envFlags = (vars: Record<string, string>): string[] =>
  Object.entries(vars).flatMap(([k, v]) => ['-e', `${k}=${v}`]);

const startCoddContainersAndBuildTools = async (opts: {
  res: StackResources;
  stackDir: string;
  fp: string;
  targetPort: number;
  shimBinDir: string;
}) => {
  const { res, stackDir, fp, targetPort, shimBinDir } = opts;
  const { bin } = res;
  const envMap = parseDotEnvFile(join(stackDir, '.env'));
  const netName = `migtest-${fp}-net`;
  const dataVol = `migtest-${fp}-data`;
  const keyVol = `migtest-${fp}-key`;
  const mongoCtr = `migtest-${fp}`;
  const toolsImg = 'migtest-tools:9.0';

  expect(runCmd(bin, ['network', 'create', netName], 20_000).status).toBe(0);
  res.networks.push(netName);
  expect(runCmd(bin, ['volume', 'create', dataVol], 20_000).status).toBe(0);
  res.volumes.push(dataVol);
  expect(runCmd(bin, ['volume', 'create', keyVol], 20_000).status).toBe(0);
  res.volumes.push(keyVol);

  const entryScript =
    'f=/etc/mongo/keyfile/mongodb-keyfile\n[ -s "$f" ] || head -c 756 /dev/urandom | base64 | tr -d "\\n" > "$f"\nchown mongodb:mongodb "$f" && chmod 400 "$f"\nexec docker-entrypoint.sh "$@"\n';
  expect(
    runCmd(bin, [
      'run',
      '-d',
      '--name',
      mongoCtr,
      '--network',
      netName,
      '--network-alias',
      'mongo',
      '-p',
      `127.0.0.1:${targetPort}:${targetPort}`,
      ...envFlags({
        MONGO_PORT: String(targetPort),
        MONGO_INITDB_ROOT_USERNAME: envMap.MONGO_INITDB_ROOT_USERNAME!,
        MONGO_INITDB_ROOT_PASSWORD: envMap.MONGO_INITDB_ROOT_PASSWORD!,
      }),
      '-v',
      `${dataVol}:/data/db`,
      '-v',
      `${join(stackDir, 'mongod.conf')}:/etc/mongo/mongod.conf:ro`,
      '-v',
      `${keyVol}:/etc/mongo/keyfile`,
      '--entrypoint',
      'sh',
      DST_IMG,
      '-c',
      entryScript,
      '--',
      '--config',
      '/etc/mongo/mongod.conf',
      '--port',
      String(targetPort),
      '--wiredTigerCacheSizeGB',
      envMap.WT_CACHE_GB || '0.5',
    ]).status,
  ).toBe(0);
  res.containers.push(mongoCtr);

  await waitMongoReady(
    bin,
    mongoCtr,
    targetPort,
    envMap.MONGO_INITDB_ROOT_USERNAME!,
    envMap.MONGO_INITDB_ROOT_PASSWORD!,
  );

  expect(
    runCmd(bin, [
      'run',
      '--rm',
      '--network',
      netName,
      ...envFlags({
        MONGO_HOST: 'mongo',
        MONGO_PORT: String(targetPort),
        RS_NAME: envMap.RS_NAME || 'rs0',
        RS_ROLE: 'primary',
        MONGO_INITDB_ROOT_USERNAME: envMap.MONGO_INITDB_ROOT_USERNAME!,
        MONGO_INITDB_ROOT_PASSWORD: envMap.MONGO_INITDB_ROOT_PASSWORD!,
        MONGO_APP_DATABASE: envMap.MONGO_APP_DATABASE!,
        MONGO_APP_USER: envMap.MONGO_APP_USER!,
        MONGO_APP_PASSWORD: envMap.MONGO_APP_PASSWORD!,
        MONGO_BACKUP_USER: envMap.MONGO_BACKUP_USER!,
        MONGO_BACKUP_PASSWORD: envMap.MONGO_BACKUP_PASSWORD!,
      }),
      '-v',
      `${join(stackDir, 'init.js')}:/init/init.js:ro`,
      '--entrypoint',
      'mongosh',
      DST_IMG,
      '--nodb',
      '--quiet',
      '--file',
      '/init/init.js',
    ]).status,
  ).toBe(0);

  expect(
    runCmd(
      bin,
      [
        'build',
        '-t',
        toolsImg,
        '--build-arg',
        `MONGO_IMAGE=${DST_IMG}`,
        '--build-arg',
        `BUN_IMAGE=${BUN_IMG}`,
        '-f',
        join(stackDir, 'Dockerfile'),
        stackDir,
      ],
      180_000,
    ).status,
  ).toBe(0);
  res.images.push(toolsImg);

  const composeShim = join(shimBinDir, 'podman-compose');
  writeFileSync(
    composeShim,
    `#!/bin/sh\nset -e\nset -a\n. ./.env\nset +a\nexec "${bin}" run --rm --network "${netName}" -e MONGO_HOST=mongo -e MONGO_PORT="${targetPort}" -e RS_NAME="\${RS_NAME:-rs0}" -e MONGO_INITDB_ROOT_USERNAME -e MONGO_INITDB_ROOT_PASSWORD -e MONGO_APP_DATABASE -e MONGO_APP_USER -e MONGO_APP_PASSWORD -e MONGO_EXTRA_APPS -e MONGO_BACKUP_USER -e MONGO_BACKUP_PASSWORD -e BACKUP_CONCURRENCY=1 -e BACKUP_MIN_FREE_MB=1 -e BACKUP_MAX_TOTAL_MB=0 -e KEEP_DAILY=7 -e KEEP_WEEKLY=4 -v "\${BACKUP_DIR}:/backup" "${toolsImg}" bun run backup.ts\n`,
    { mode: 0o755 },
  );
  chmodSync(composeShim, 0o755);

  return { netName, toolsImg };
};

const provisionRealCoddStack = async (res: StackResources) => {
  const workDir = mkdtempSync(join(tmpdir(), 'codd-rmt-e2e-'));
  res.tempDirs.push(workDir);
  const backupRoot = join(workDir, 'backups');
  const shimBinDir = join(workDir, 'shim-bin');
  mkdirSync(backupRoot, { recursive: true, mode: 0o700 });
  mkdirSync(shimBinDir, { recursive: true, mode: 0o755 });

  const podmanShim = join(shimBinDir, 'podman');
  writeFileSync(podmanShim, `#!/bin/sh\nexec "${res.bin}" "$@"\n`, {
    mode: 0o755,
  });
  chmodSync(podmanShim, 0o755);

  const sshd = await startEphemeralSshd(workDir);
  res.procs.push(sshd.proc);

  const targetPort = await freePort();
  const manifestPath = join(workDir, 'deploy.json');
  writeFileSync(
    manifestPath,
    JSON.stringify({
      mode: 'single',
      name: 'sandbox',
      stackPrefix: 'migtest',
      imageTag: '9.0',
      bunImage: BUN_IMG,
      port: targetPort,
      hostPort: targetPort,
      hardware: { cpuCores: 2, memoryGb: 2, diskGb: 32 },
      apps: [{ db: 'links', user: 'linksapp' }],
      nodes: [
        {
          os: 'linux',
          podmanBin: podmanShim,
          sshTarget: `ssh -p ${sshd.port} -i ${sshd.clientKey} 127.0.0.1`,
          backupDir: backupRoot,
          stackDir: join(workDir, 'stack'),
        },
      ],
    }),
  );

  const bundle = generateBundle({
    workDir,
    manifestPath: 'deploy.json',
    outDir: join(workDir, 'dist'),
    templateDir: TEMPLATE_ROOT,
  });
  const stackDir = join(
    workDir,
    'stack',
    `migtest-sandbox-${bundle.fingerprint}`,
  );
  mkdirSync(resolve(stackDir, '..'), { recursive: true });
  expect(
    runCmd('/bin/cp', ['-R', bundle.bundleDirs[0]!, stackDir], 20_000).status,
  ).toBe(0);
  const isolatedBackupDir = bundle.backupDirs[0]!;
  mkdirSync(isolatedBackupDir, { recursive: true, mode: 0o700 });

  const { netName, toolsImg } = await startCoddContainersAndBuildTools({
    res,
    stackDir,
    fp: bundle.fingerprint,
    targetPort,
    shimBinDir,
  });

  return {
    workDir,
    manifestPath,
    sshWrap: sshd.sshWrap,
    netName,
    toolsImg,
    isolatedBackupDir,
  };
};

describe('真实 codd Podman 栈 + remote-codd-container + --post-backup E2E', () => {
  const containers: string[] = [];
  const networks: string[] = [];
  const volumes: string[] = [];
  const images: string[] = [];
  const tempDirs: string[] = [];
  const procs: ChildProcess[] = [];

  afterAll(async () => {
    for (const p of procs.splice(0)) await killChildGracefully(p);
    if (PODMAN_ENV) {
      const { bin } = PODMAN_ENV;
      for (const c of containers.splice(0).reverse()) {
        runCmd(bin, ['rm', '-fv', c], 30_000);
      }
      for (const n of networks.splice(0).reverse()) {
        runCmd(bin, ['network', 'rm', '-f', n], 30_000);
      }
      for (const v of volumes.splice(0).reverse()) {
        runCmd(bin, ['volume', 'rm', '-f', v], 30_000);
      }
      for (const i of images.splice(0).reverse()) {
        runCmd(bin, ['rmi', '-f', i], 30_000);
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

  test.skipIf(PODMAN_ENV === null)(
    'Flow 1 (--from-archive) + Flow 2 (远端直导 mongo:7.0->9.0) + Flow 3 (--post-backup 真实 make backup)',
    async () => {
      const bin = PODMAN_ENV!.bin;
      const stack = await provisionRealCoddStack({
        bin,
        containers,
        networks,
        volumes,
        images,
        tempDirs,
        procs,
      });

      const srcCtr = `codd-rmt-src-${Date.now().toString(36)}`;
      const srcPwd = 'SrcRemoteP@ss#70';
      expect(
        runCmd(bin, [
          'run',
          '-d',
          '--name',
          srcCtr,
          '--network',
          stack.netName,
          '--network-alias',
          'srcmongo',
          '-e',
          'MONGO_INITDB_ROOT_USERNAME=srcroot',
          '-e',
          `MONGO_INITDB_ROOT_PASSWORD=${srcPwd}`,
          SRC_IMG,
        ]).status,
      ).toBe(0);
      containers.push(srcCtr);
      await waitMongoReady(bin, srcCtr, 27017, 'srcroot', srcPwd);

      expect(
        runCmd(
          bin,
          [
            'exec',
            '-e',
            'HOME=/tmp',
            '-e',
            `U=mongodb://srcroot:${encodeURIComponent(srcPwd)}@127.0.0.1:27017/admin?authSource=admin`,
            srcCtr,
            'mongosh',
            '--nodb',
            '--quiet',
            '--eval',
            'const d = new Mongo(process.env.U).getDB("huso"); d.getCollection("invite codes").insertMany([{code:"R1"},{code:"R2"}]); d.getCollection("invite codes").createIndex({code:1},{name:"code_u",unique:true}); d.getCollection("user notes").insertOne({body:"remote container test"}); d.getCollection("user notes").createIndex({body:"text"},{name:"body_txt"});',
          ],
          30_000,
        ).status,
      ).toBe(0);

      const offlineArchive = join(stack.workDir, 'offline-70.archive.gz');
      const dumped = spawnSync(
        bin,
        [
          'exec',
          srcCtr,
          'mongodump',
          '-u',
          'srcroot',
          '-p',
          srcPwd,
          '--authenticationDatabase',
          'admin',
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
      expect(dumped.status).toBe(0);
      writeFileSync(offlineArchive, dumped.stdout);

      const resolveBackend: NonNullable<
        MigratePipelineDeps['resolveBackend']
      > = async (opts) => {
        const b = await tryCreateRemoteCoddContainerBackend({
          coddTarget: opts.coddTarget!,
          toolsImageOverride: opts.toolsImage,
          cleanup: opts.cleanup,
          locale: opts.locale,
          sshBinOverride: stack.sshWrap,
        });
        expect(b).not.toBeNull();
        return b!;
      };

      const r1 = await runMigratePipeline(
        {
          source: { kind: 'archive', archivePath: offlineArchive },
          target: {
            kind: 'codd-manifest',
            manifestPath: stack.manifestPath,
            workDir: stack.workDir,
          },
          mappings: [{ fromDb: 'huso', toDb: 'links' }],
          tools: 'container',
          minFreeMb: 1,
          locale: 'en',
        },
        { resolveBackend },
      );
      expect(r1.ok).toBe(true);
      expect(r1.preflight.tools.backend).toBe('remote-codd-container');
      expect(r1.preflight.tools.toolsImage).toBe(stack.toolsImg);
      expect(r1.transfers[0]?.remoteSha256Matched).toBe(true);
      expect(r1.reconciled[0]?.ok).toBe(true);
      expect(r1.reconciled[0]?.verifiedWithUser).toBe('linksapp');

      const r2 = await runMigratePipeline(
        {
          source: {
            kind: 'uri',
            uri: 'mongodb://srcmongo:27017/huso',
            username: 'srcroot',
            password: srcPwd,
            authSource: 'admin',
          },
          target: {
            kind: 'codd-manifest',
            manifestPath: stack.manifestPath,
            workDir: stack.workDir,
          },
          mappings: [{ fromDb: 'huso', toDb: 'links' }],
          drop: true,
          postBackup: true,
          tools: 'container',
          minFreeMb: 1,
          locale: 'en',
        },
        { resolveBackend },
      );
      expect(r2.ok).toBe(true);
      expect(r2.preflight.sourceVersion?.startsWith('7.0.')).toBe(true);
      expect(r2.preflight.targetVersion.startsWith('9.0.')).toBe(true);
      expect(r2.crossVersionWarnings.length).toBeGreaterThanOrEqual(1);
      expect(r2.reconciled[0]?.ok).toBe(true);
      expect(r2.postBackup?.executed).toBe(true);

      const backups = readdirSync(stack.isolatedBackupDir).filter((f) =>
        f.endsWith('.archive.gz'),
      );
      expect(backups.length).toBeGreaterThanOrEqual(1);
      expect(backups[0]).toMatch(/^mongo-links-.*\.archive\.gz$/);
    },
    300_000,
  );
});
