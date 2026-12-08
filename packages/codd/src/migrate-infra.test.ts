/**
 * `@iyowei/codd` 迁移基础设施单元测试:
 * 覆盖 `codd` 清单孤儿库拦截、SSH 隧道参数安全与零僵尸进程清理、
 * 以及 `0600` 临时凭据配置文件的权限与异常自毁保证。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  chmodSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  MigrateError,
  buildMongoConnectionUri,
  generateBundle,
  loadCoddMigrationTarget,
  parseMongoUri,
} from './index.ts';
import { runPostBackupHelper } from './migrate-backend-types.ts';
import { buildPreflightUris, openEndpointTunnels } from './migrate-connect.ts';
import {
  createCleanupManager,
  withTempSecretConfigFile,
} from './migrate-exec.ts';
import { spawnChecked } from './migrate-io.ts';
import { buildRemotePodmanArgs } from './migrate-remote-tools.ts';
import { buildSshTunnelArgs, openSshTunnel } from './migrate-tunnel.ts';
import { validateCoreInputs } from './migrate-validate.ts';

const SOURCE_TEMPLATE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../template',
);

const tempDirs: string[] = [];
const makeTempDir = (): string => {
  const d = mkdtempSync(join(tmpdir(), 'codd-mig-infra-'));
  tempDirs.push(d);
  return d;
};

afterEach(() => {
  for (const d of tempDirs.splice(0)) {
    rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
}, 30_000);

describe('codd 清单解析与孤儿库拦截', () => {
  test('只读加载 deploy.json 与 .codd-state/, 拦截未声明的孤儿目标库', async () => {
    const dir = makeTempDir();
    const manifestPath = join(dir, 'deploy.json');
    const manifest = {
      mode: 'single' as const,
      name: 'prod',
      port: 27117,
      hardware: { cpuCores: 2, memoryGb: 2, diskGb: 32 },
      apps: [{ db: 'links', user: 'linksuser' }],
      nodes: [
        {
          os: 'linux' as const,
          sshTarget: 'ssh -p 2222 ops@10.0.0.9',
          backupDir: '/var/backups/mongo',
        },
      ],
    };
    writeFileSync(manifestPath, JSON.stringify(manifest, null, 2));
    const gen = generateBundle({
      workDir: dir,
      globalStateDir: join(dir, 'state'),
      manifestPath: 'deploy.json',
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    const secretsText = readFileSync(
      join(gen.bundleDirs[0]!, '.env.secrets'),
      'utf8',
    );

    // 目标库 'orphan' 不在 apps 中 -> ORPHAN_DB_FORBIDDEN
    let orphanErr: unknown;
    try {
      loadCoddMigrationTarget({
        manifestPath,
        mappings: [{ fromDb: 'huso', toDb: 'orphan' }],
        readRemoteSecrets: () => secretsText,
      });
    } catch (e) {
      orphanErr = e;
    }
    expect(orphanErr).toBeInstanceOf(MigrateError);
    expect((orphanErr as MigrateError).code).toBe('ORPHAN_DB_FORBIDDEN');
    expect((orphanErr as MigrateError).message).toContain('make init');

    // 目标库 'links' 在 apps 中 -> 从伴生锁与目标 .env.secrets 正常解析 sshTarget、root 与 linksuser 凭证
    const target = loadCoddMigrationTarget({
      manifestPath,
      mappings: [{ fromDb: 'huso', toDb: 'links' }],
      readRemoteSecrets: () => secretsText,
    });
    expect(target.deployId).toBe('single-prod');
    expect(target.sshTarget?.target).toBe('ops@10.0.0.9');
    expect(target.sshTarget?.port).toBe(2222);
    expect(target.apps.links?.user).toBe('linksuser');
    expect(target.apps.links?.password).toMatch(/^[A-Za-z0-9]+$/);
    expect(target.rootPassword).toMatch(/^[A-Za-z0-9]+$/);

    // runPostBackupHelper 远端 SSH 自动注入 podmanBin/Homebrew/pipx PATH 并合并脱敏 stdout+stderr
    if (process.platform !== 'win32') {
      const fakeSsh = join(dir, 'fake-ssh.sh');
      const appPwd = target.apps.links!.password!;
      writeFileSync(
        fakeSsh,
        `#!/bin/sh\nprintf 'ARGS:%s\\nSTDOUT_DIAG: missing pwd=${appPwd}\\n' "$*"\nprintf 'make: *** [check-env] Error 1\\n' >&2\nexit 2\n`,
        { mode: 0o755 },
      );
      chmodSync(fakeSsh, 0o755);
      let pbErr: unknown;
      try {
        await runPostBackupHelper(
          { ...target, podmanBin: '/custom/podman/bin/podman' },
          undefined,
          'en',
          fakeSsh,
        );
      } catch (e) {
        pbErr = e;
      }
      expect(pbErr).toBeInstanceOf(MigrateError);
      const m = pbErr as MigrateError;
      expect(m.code).toBe('POST_BACKUP_FAILED');
      expect(m.message).toContain(
        'PATH="/custom/podman/bin:/opt/homebrew/bin:/usr/local/bin:$HOME/.local/bin:$PATH"',
      );
      expect(m.message).toContain('STDOUT_DIAG: missing pwd=[**REDACTED**]');
      expect(m.message).toContain('make: *** [check-env] Error 1');
      expect(m.message).not.toContain(appPwd);
    }
  }, 20_000);

  test('摘要钉死 imageTag 正确推导 toolsImage, multiNetAlias 推导 containerHost, k8s-single --to-host 补齐 directConnection', () => {
    const dir = makeTempDir();
    const manifestPath = join(dir, 'deploy.json');
    const digest = `9.0.8@sha256:${'a1b2c3d4e5f6'.repeat(5)}abcd`;
    writeFileSync(
      manifestPath,
      JSON.stringify({
        mode: 'single',
        name: 'pinned',
        imageTag: digest,
        multiNetAlias: true,
        hardware: { cpuCores: 2, memoryGb: 2, diskGb: 32 },
        apps: [{ db: 'links', user: 'linksuser' }],
        nodes: [{ os: 'linux', backupDir: '/var/backups/mongo' }],
      }),
    );
    const bundle = generateBundle({
      workDir: dir,
      globalStateDir: join(dir, 'state'),
      manifestPath: 'deploy.json',
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    const target = loadCoddMigrationTarget({
      manifestPath,
      mappings: [{ fromDb: 'huso', toDb: 'links' }],
      rootPassword: 'TestRootPassword123',
    });
    expect(target.toolsImage).toBe('mongo-tools:9.0.8-a1b2c3d4e5f6');
    expect(target.containerHost).toBe(`mongo-${bundle.fingerprint}`);

    // k8s-single + --to-host 必须附带 directConnection=true
    const k8sDir = makeTempDir();
    const k8sPath = join(k8sDir, 'k8s.json');
    writeFileSync(
      k8sPath,
      JSON.stringify({
        mode: 'k8s-single',
        name: 'kprod',
        hardware: { cpuCores: 2, memoryGb: 2, diskGb: 32 },
        apps: [{ db: 'links', user: 'linksuser' }],
        k8s: { namespace: 'data' },
      }),
    );
    generateBundle({
      workDir: k8sDir,
      globalStateDir: join(k8sDir, 'state'),
      manifestPath: 'k8s.json',
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    const k8sTarget = loadCoddMigrationTarget({
      manifestPath: k8sPath,
      hostOverride: '127.0.0.1:27117',
      mappings: [{ fromDb: 'huso', toDb: 'links' }],
      readK8sSecret: () => ({
        'root-password': 'K8sRootPassword123',
        'app-password': 'K8sAppPassword123',
      }),
    });
    expect(k8sTarget.rootPassword).toBe('K8sRootPassword123');
    expect(k8sTarget.apps.links?.password).toBe('K8sAppPassword123');
    const uris = buildPreflightUris({
      options: {
        source: { kind: 'archive', archivePath: '/tmp/a.gz' },
        target: {
          kind: 'codd-manifest',
          manifestPath: k8sPath,
          hostOverride: '127.0.0.1:27117',
        },
        mappings: [{ fromDb: 'huso', toDb: 'links' }],
      },
      validated: {
        mappings: [{ fromDb: 'huso', toDb: 'links' }],
        coddTarget: k8sTarget,
      },
    });
    expect(uris.targetAdminUri).toContain('directConnection=true');
  });
});

describe('SSH 隧道参数安全与生命周期零僵尸清理', () => {
  test('buildSshTunnelArgs 包含全部必需安全与保活参数且不硬编码本地端口', () => {
    const args = buildSshTunnelArgs({
      parsedSsh: {
        target: 'ops@10.0.0.9',
        port: 2222,
        identityFile: '~/.ssh/id_ed25519',
        normalized: 'ssh -p 2222 -i ~/.ssh/id_ed25519 ops@10.0.0.9',
        rsyncRshFlag: '',
      },
      localPort: 54321,
      remoteHost: '127.0.0.1',
      remotePort: 27117,
    });
    expect(args).toContain('-N');
    expect(args).toContain('-T');
    expect(args).toContain('ExitOnForwardFailure=yes');
    expect(args).toContain('BatchMode=yes');
    expect(args).toContain('ServerAliveInterval=30');
    expect(args).toContain('ServerAliveCountMax=3');
    expect(args).toContain('ConnectTimeout=15');
    expect(args).toContain('-L');
    expect(args).toContain('127.0.0.1:54321:127.0.0.1:27117');
    expect(args.slice(-2)).toEqual(['--', 'ops@10.0.0.9']);
  });

  test.skipIf(process.platform === 'win32')(
    'openSshTunnel 绑定随机端口、主动探活就绪并在关闭或 Abort 后彻底终止子进程 (零僵尸)',
    async () => {
      const dir = makeTempDir();
      const fakeSsh = join(dir, 'fake-ssh.sh');
      writeFileSync(
        fakeSsh,
        '#!/bin/sh\ntrap "exit 0" TERM INT\nwhile true; do sleep 1; done\n',
      );
      chmodSync(fakeSsh, 0o755);

      let probes = 0;
      const listener = createServer();
      await new Promise<void>((res) => listener.listen(0, '127.0.0.1', res));
      const cleanup = createCleanupManager();
      try {
        const handle = await openSshTunnel({
          sshTarget: 'ops@example.com',
          remoteHost: '127.0.0.1',
          remotePort: 27017,
          cleanup,
          sshBinOverride: fakeSsh,
          probePort: async () => {
            probes += 1;
            return probes >= 2;
          },
        });
        expect(handle.localHost).toBe('127.0.0.1');
        expect(handle.localPort).toBeGreaterThan(0);
        expect(probes).toBeGreaterThanOrEqual(2);
        const pid = handle.pid!;
        expect(pid).toBeGreaterThan(0);

        await handle.close();
        let alive = true;
        try {
          process.kill(pid, 0);
        } catch {
          alive = false;
        }
        expect(alive).toBe(false);
        expect(existsSync(fakeSsh)).toBe(true);
      } finally {
        listener.close();
        await cleanup.cleanupAll();
        cleanup.dispose();
      }
    },
    20_000,
  );
});

describe('0600 临时凭据配置文件安全生命周期', () => {
  test('异常退出后仍可靠删除 0600 临时配置文件与父目录', async () => {
    const cleanup = createCleanupManager();
    let capturedDir = '';
    let capturedFile = '';
    let modeOctal = '';
    try {
      await expect(
        withTempSecretConfigFile(
          'codd-mig-test',
          'uri: "mongodb://user:pass@127.0.0.1:27017/"\n',
          cleanup,
          async (dir, filePath) => {
            capturedDir = dir;
            capturedFile = filePath;
            expect(existsSync(filePath)).toBe(true);
            if (process.platform !== 'win32') {
              modeOctal = (statSync(filePath).mode % 0o1000).toString(8);
            }
            throw new Error('boom');
          },
        ),
      ).rejects.toThrow('boom');
      if (process.platform !== 'win32') {
        expect(modeOctal).toBe('600');
      }
      expect(existsSync(capturedFile)).toBe(false);
      expect(existsSync(capturedDir)).toBe(false);
    } finally {
      cleanup.dispose();
    }
  });
});

describe('远端容器参数安全与边界组合拦截', () => {
  test.skipIf(process.platform === 'win32')(
    'buildRemotePodmanArgs 经 SSH 空格拼接 + POSIX Shell 词法解析后参数零丢失且可执行',
    async () => {
      const args = buildRemotePodmanArgs({
        podmanBin: 'podman',
        image: 'mongo-tools:9.0',
        networkMode: 'bridge',
        networkName: 'mongo-prod-abcd1234-net',
        mountDir: '/tmp/codd-mig-abc123',
      });
      expect(args).toContain('--entrypoint=');
      expect(args).not.toContain('');
      const b64Expr = args.at(-1)!;
      expect(b64Expr.startsWith('\'eval(Buffer.from("')).toBe(true);
      expect(b64Expr.endsWith('","base64").toString())\'')).toBe(true);
      // 模拟 OpenSSH 将远端参数以空格拼接交给远端 /bin/sh -c 解析
      const res = await spawnChecked({
        bin: '/bin/sh',
        args: ['-c', `printf '%s\\n' ${args.join(' ')}`],
        timeoutMs: 20_000,
      });
      expect(res.code).toBe(0);
      const parsedTokens = res.stdout.trim().split('\n');
      expect(parsedTokens[0]).toBe('podman');
      expect(parsedTokens).toContain('--entrypoint=');
      expect(parsedTokens).toContain('mongo-tools:9.0');
      expect(parsedTokens).toContain('/usr/local/bin/bun');
      expect(parsedTokens.at(-1)).toMatch(
        /^eval\(Buffer\.from\("[A-Za-z0-9+/=]+","base64"\)\.toString\(\)\)$/,
      );
      const b64Match = /Buffer\.from\("([A-Za-z0-9+/=]+)","base64"\)/.exec(
        parsedTokens.at(-1)!,
      );
      expect(b64Match).not.toBeNull();
      const decodedRunner = Buffer.from(b64Match![1]!, 'base64').toString(
        'utf8',
      );
      expect(decodedRunner).toContain('const MAX_BUF = 64 * 1024 * 1024;');
      expect(decodedRunner).toContain(
        'stdio: ["ignore", "inherit", "inherit"]',
      );
      expect(decodedRunner).toContain('process.exitCode =');
      expect(decodedRunner).not.toContain('process.exit(');
      expect(decodedRunner).not.toContain('require(');

      // 模拟 codd mongo-tools 容器 WORKDIR /app ("type": "module") 真实执行 eval(Buffer.from(...))
      const esmDir = makeTempDir();
      writeFileSync(
        join(esmDir, 'package.json'),
        JSON.stringify({ name: 'codd-tools-esm', type: 'module' }),
      );
      const runVer = await spawnChecked({
        bin: process.execPath,
        args: ['-e', parsedTokens.at(-1)!],
        cwd: esmDir,
        stdinData: JSON.stringify({ op: 'versions' }),
        timeoutMs: 20_000,
      });
      expect(runVer.code, runVer.stderr).toBe(0);
      expect(runVer.stdout).toContain('__CODD_MIGRATE_JSON__:');

      // 验证 inherit stdio + process.exitCode 在 >2 MiB stdout & stderr 管道下零截断、零 ENOBUFS
      const expectedLen = 2_200_000;
      const emitBig = `process.stdout.write("A".repeat(${expectedLen})); process.stderr.write("E".repeat(${expectedLen}));`;
      const bigDriver = `const { spawnSync } = require("node:child_process"); const r = spawnSync(process.execPath, ["-e", ${JSON.stringify(emitBig)}], { stdio: ["ignore", "inherit", "inherit"] }); process.exitCode = r.status ?? 1;`;
      const bigRes = await spawnChecked({
        bin: process.execPath,
        args: ['-e', bigDriver],
        timeoutMs: 20_000,
      });
      expect(bigRes.code).toBe(0);
      expect(bigRes.stdout.length).toBe(expectedLen);
      expect(bigRes.stderr.length).toBe(expectedLen);
    },
    20_000,
  );

  test('mongodb+srv:// 不附加 directConnection 且禁止与 --from-ssh 隧道混用', async () => {
    const srvParsed = parseMongoUri('mongodb+srv://cluster0.example.net/huso');
    const built = buildMongoConnectionUri({
      parsed: srvParsed,
      forceDirectConnection: true,
    });
    expect(built).not.toContain('directConnection');

    const cleanup = createCleanupManager();
    try {
      let caught: unknown;
      try {
        await openEndpointTunnels({
          options: {
            source: {
              kind: 'uri',
              uri: 'mongodb+srv://cluster0.example.net/huso',
              sshTarget: 'ops@jumpbox',
            },
            target: { kind: 'uri', uri: 'mongodb://127.0.0.1:27017/links' },
            mappings: [{ fromDb: 'huso', toDb: 'links' }],
          },
          validated: {
            srcParsed: srvParsed,
            dstParsed: parseMongoUri('mongodb://127.0.0.1:27017/links'),
            mappings: [{ fromDb: 'huso', toDb: 'links' }],
          },
          backend: {
            info: { backend: 'local-bin' },
            requiresRemoteArchiveTransfer: false,
          } as never,
          cleanup,
          tunnels: [],
        });
      } catch (e) {
        caught = e;
      }
      expect(caught).toBeInstanceOf(MigrateError);
      expect((caught as MigrateError).code).toBe('INVALID_ARGUMENT');
    } finally {
      cleanup.dispose();
    }
  });

  test('--from-archive 与 --strip-deprecated-index-options 组合时显式拦截防静默丢索引', () => {
    let caught: unknown;
    try {
      validateCoreInputs({
        source: { kind: 'archive', archivePath: '/tmp/old.archive.gz' },
        target: { kind: 'uri', uri: 'mongodb://127.0.0.1:27017/links' },
        mappings: [{ fromDb: 'huso', toDb: 'links' }],
        stripDeprecatedIndexOptions: true,
      });
    } catch (e) {
      caught = e;
    }
    expect(caught).toBeInstanceOf(MigrateError);
    expect((caught as MigrateError).code).toBe('INVALID_ARGUMENT');
  });
});
