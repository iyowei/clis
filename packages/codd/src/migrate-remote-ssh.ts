/**
 * 远端目标主机 SSH 暂存目录生命周期、SHA-256 校验流式传输、磁盘空间检查与容器内 Bun 启动器原语。
 * 安全约束:
 * - 暂存目录名在本地用随机 24 位 hex 生成并在派生 `ssh` 之前注册 `cleanupRemote`, 中途 `Ctrl+C` 或异常亦必清远端半成品;
 * - 全部动态参数 (URI/密码/脚本/含空格集合名) 经 JSON 走 stdin 投喂, 绝不拼接进远端 Shell。
 */
import { randomBytes } from 'node:crypto';
import { stat } from 'node:fs/promises';

import { type CoddLocale, loc } from './locale.ts';
import {
  SAFE_REMOTE_DIR_RE,
  buildSshBaseArgs,
} from './migrate-backend-types.ts';
import {
  type CleanupManager,
  resolveSshBinary,
  wrapRedactedError,
} from './migrate-exec.ts';
import { spawnChecked } from './migrate-io.ts';
import { type DiskSpaceCheck, MigrateError } from './migrate-types.ts';
import type { ParsedSshTarget } from './types.ts';

const SAFE_CONTAINER_TOKEN_RE = /^[A-Za-z0-9._:/@-]+$/;
const STAGE_NAME_RE = /^codd-mig-[0-9a-f]{24}$/;

const REMOTE_CONTAINER_BUN_RUNNER = [
  '(async () => {',
  '  const { spawnSync } = await import("node:child_process");',
  '  const { createHash } = await import("node:crypto");',
  '  const { chmodSync, createReadStream, existsSync, mkdtempSync, rmSync, statSync, writeFileSync } = await import("node:fs");',
  '  const { tmpdir } = await import("node:os");',
  '  const { join } = await import("node:path");',
  '  const { Writable } = await import("node:stream");',
  '  const { pipeline } = await import("node:stream/promises");',
  '  const { createGunzip } = await import("node:zlib");',
  '  const MAX_BUF = 64 * 1024 * 1024;',
  '  const resolveTool = (n) => ["/usr/bin/" + n, "/usr/local/bin/" + n].find((p) => existsSync(p)) || "/usr/bin/" + n;',
  '  const chunks = [];',
  '  for await (const c of process.stdin) chunks.push(Buffer.from(c));',
  '  const req = JSON.parse(Buffer.concat(chunks).toString("utf8"));',
  '  if (req.op === "versions") {',
  '    const out = {};',
  '    for (const t of ["mongodump", "mongorestore", "mongosh"]) {',
  '      const r = spawnSync(resolveTool(t), ["--version"], { encoding: "utf8", maxBuffer: MAX_BUF, stdio: ["ignore", "pipe", "pipe"] });',
  '      out[t] = r.status === 0 ? String(r.stdout || "").trim() : "";',
  '    }',
  '    process.stdout.write("__CODD_MIGRATE_JSON__:" + JSON.stringify(out) + "\\n");',
  '    process.exitCode = 0;',
  '    return;',
  '  }',
  '  if (req.op === "mongosh") {',
  '    const res = spawnSync(resolveTool("mongosh"), ["--nodb", "--quiet", "--eval", req.script], {',
  '      env: { ...process.env, CODD_MONGO_URI: req.uri }, stdio: ["ignore", "inherit", "inherit"]',
  '    });',
  '    if (res.error) { console.error(res.error.message || String(res.error)); process.exitCode = 1; return; }',
  '    process.exitCode = res.status ?? 1;',
  '    return;',
  '  }',
  '  const bin = resolveTool(req.op === "mongodump-verify" ? "mongodump" : req.op);',
  '  const dir = mkdtempSync(join(tmpdir(), "codd-rmig-"));',
  '  let exitCode = 0;',
  '  try {',
  '    chmodSync(dir, 0o700);',
  '    const cfg = join(dir, "tool.yml");',
  '    writeFileSync(cfg, "uri: " + JSON.stringify(req.uri) + "\\n", { mode: 0o600 });',
  '    chmodSync(cfg, 0o600);',
  '    if (req.op === "mongodump-verify" && req.archiveFile) {',
  '      writeFileSync(req.archiveFile, "", { mode: 0o600 });',
  '      chmodSync(req.archiveFile, 0o600);',
  '    }',
  '    const res = spawnSync(bin, ["--config=" + cfg, ...req.args], { stdio: ["ignore", "inherit", "inherit"] });',
  '    if (res.error) {',
  '      console.error(res.error.message || String(res.error));',
  '      exitCode = 1;',
  '    } else if ((res.status ?? 1) !== 0) {',
  '      exitCode = res.status ?? 1;',
  '    } else if (req.op === "mongodump-verify" && req.archiveFile) {',
  '      chmodSync(req.archiveFile, 0o600);',
  '      const st = statSync(req.archiveFile);',
  '      if (st.size === 0) {',
  '        console.error("Empty archive dumped");',
  '        exitCode = 1;',
  '      } else {',
  '        await pipeline(createReadStream(req.archiveFile), createGunzip(), new Writable({ write(_c, _e, cb) { cb(); } }));',
  '        const hash = createHash("sha256");',
  '        await pipeline(createReadStream(req.archiveFile), new Writable({ write(c, _e, cb) { hash.update(c); cb(); } }));',
  '        process.stdout.write("\\n__CODD_MIGRATE_JSON__:" + JSON.stringify({ sizeBytes: st.size, sha256: hash.digest("hex") }) + "\\n");',
  '      }',
  '    }',
  '  } finally {',
  '    rmSync(dir, { recursive: true, force: true });',
  '  }',
  '  process.exitCode = exitCode;',
  '})().catch((err) => {',
  '  console.error(err instanceof Error ? err.message : String(err));',
  '  process.exitCode = 1;',
  '});',
].join('\n');

const REMOTE_RUNNER_B64 = Buffer.from(
  REMOTE_CONTAINER_BUN_RUNNER,
  'utf8',
).toString('base64');

export const assertSafeRemoteToken = (
  val: string | undefined,
  label: string,
  locale?: CoddLocale,
): string => {
  if (!val || !SAFE_CONTAINER_TOKEN_RE.test(val)) {
    throw new MigrateError(
      'TOOLS_UNAVAILABLE',
      loc(
        locale,
        `远端容器参数 ${label} 格式非法: ${String(val)}`,
        `Invalid remote container parameter ${label}: ${String(val)}`,
      ),
    );
  }
  return val;
};

/** 构造经 SSH 远端 POSIX Shell 拼接后仍 100% 安全的 `podman run` 参数数组 */
export const buildRemotePodmanArgs = (opts: {
  podmanBin: string;
  image: string;
  networkMode: 'bridge' | 'host';
  networkName?: string;
  mountDir?: string;
  mountMode?: 'ro' | 'rw';
}): string[] => {
  const args = [opts.podmanBin, 'run', '--rm', '-i'];
  if (opts.networkMode === 'host') {
    args.push('--network=host');
  } else if (opts.networkName) {
    args.push(`--network=${opts.networkName}`);
  }
  if (opts.mountDir) {
    args.push('-v', `${opts.mountDir}:/codd-work:${opts.mountMode ?? 'ro'}`);
  }
  args.push(
    '--entrypoint=',
    opts.image,
    '/usr/local/bin/bun',
    '-e',
    `'eval(Buffer.from("${REMOTE_RUNNER_B64}","base64").toString())'`,
  );
  return args;
};

export const removeRemoteStageDir = async (opts: {
  sshBin: string;
  sshBase: readonly string[];
  targetHost: string;
  stageName: string;
  resolvedRemoteDir?: string;
}): Promise<void> => {
  const { sshBin, sshBase, targetHost, stageName, resolvedRemoteDir } = opts;
  if (resolvedRemoteDir && SAFE_REMOTE_DIR_RE.test(resolvedRemoteDir)) {
    await spawnChecked({
      bin: sshBin,
      args: [
        ...sshBase,
        '--',
        targetHost,
        'rm',
        '-rf',
        '--',
        resolvedRemoteDir,
      ],
      timeoutMs: 15_000,
    }).catch(() => undefined);
    return;
  }
  if (!STAGE_NAME_RE.test(stageName)) return;
  await spawnChecked({
    bin: sshBin,
    args: [
      ...sshBase,
      '--',
      targetHost,
      `rm -rf -- "\${TMPDIR:-/tmp}/${stageName}"`,
    ],
    timeoutMs: 15_000,
  }).catch(() => undefined);
};

/** 跨主机流式传输归档到远端目标并复算 SHA-256 逐字节比对一致 (中途取消/失败均清理远端目录) */
export const transferArchiveViaSshWithSha256 = async (opts: {
  sshTarget: ParsedSshTarget;
  localPath: string;
  expectedSha256: string;
  cleanup?: CleanupManager;
  locale?: CoddLocale;
  sshBinOverride?: string;
  extraSshArgs?: readonly string[];
}): Promise<{
  remoteDir: string;
  remotePath: string;
  remoteSha256: string;
  cleanupRemote: () => Promise<void>;
}> => {
  const { sshTarget, localPath, expectedSha256, cleanup, locale } = opts;
  const sshBin = opts.sshBinOverride ?? resolveSshBinary();
  if (sshBin === null) {
    throw new MigrateError(
      'SSH_TUNNEL_FAILED',
      loc(locale, '未找到 ssh 可执行文件', 'ssh executable not found'),
    );
  }
  const st = await stat(localPath);
  if (!st.isFile() || st.size === 0) {
    throw new MigrateError(
      'INTEGRITY_FAILED',
      loc(
        locale,
        `待传输归档无效或为空: ${localPath}`,
        `Archive to transfer is invalid or empty: ${localPath}`,
      ),
    );
  }

  const stageName = `codd-mig-${randomBytes(12).toString('hex')}`;
  const sshBase = [
    ...buildSshBaseArgs(sshTarget),
    ...(opts.extraSshArgs ?? []),
  ];
  let resolvedRemoteDir: string | undefined;
  let cleaned = false;

  const cleanupRemote = async (): Promise<void> => {
    if (cleaned) return;
    cleaned = true;
    await removeRemoteStageDir({
      sshBin,
      sshBase,
      targetHost: sshTarget.target,
      stageName,
      resolvedRemoteDir,
    });
  };
  const removeHook = cleanup?.addHook(cleanupRemote);

  const remoteRecvCmd = `umask 077 && d="\${TMPDIR:-/tmp}/${stageName}" && mkdir -m 700 "$d" && f="$d/archive.gz" && cat > "$f" && chmod 600 "$f" && (sha256sum "$f" 2>/dev/null || shasum -a 256 "$f") | awk -v d="$d" -v f="$f" '{print $1 "\t" d "\t" f}'`;

  const childRes = await spawnChecked({
    bin: sshBin,
    args: [...sshBase, '--', sshTarget.target, remoteRecvCmd],
    stdinFilePath: localPath,
    timeoutMs: 30 * 60 * 1000,
    cleanup,
  });

  if (childRes.cancelled) {
    await cleanupRemote();
    removeHook?.();
    throw new MigrateError(
      'CANCELLED',
      loc(locale, '迁移已取消', 'Migration cancelled'),
    );
  }
  if (childRes.code !== 0) {
    await cleanupRemote();
    removeHook?.();
    throw wrapRedactedError(
      'INTEGRITY_FAILED',
      loc(locale, '跨主机归档传输失败', 'Cross-host archive transfer failed'),
      childRes.stderr || childRes.stdout,
      [],
      locale,
    );
  }
  const parts = childRes.stdout.trim().split('\t');
  const remoteSha256 = parts[0]?.trim().toLowerCase() ?? '';
  const remoteDir = parts[1]?.trim() ?? '';
  const remotePath = parts[2]?.trim() ?? '';
  if (remoteDir && SAFE_REMOTE_DIR_RE.test(remoteDir)) {
    resolvedRemoteDir = remoteDir;
  }

  if (
    !/^[0-9a-f]{64}$/.test(remoteSha256) ||
    remoteSha256 !== expectedSha256.toLowerCase()
  ) {
    await cleanupRemote();
    removeHook?.();
    throw new MigrateError(
      'INTEGRITY_FAILED',
      loc(
        locale,
        `跨主机归档 SHA-256 校验不一致! 本地=${expectedSha256}, 远端=${remoteSha256 || '(空)'}; 已中止恢复并清理远端半成品`,
        `Cross-host archive SHA-256 mismatch! local=${expectedSha256}, remote=${remoteSha256 || '(empty)'}; aborted restore and cleaned remote staging`,
      ),
      { localSha256: expectedSha256, remoteSha256 },
    );
  }

  return {
    remoteDir,
    remotePath,
    remoteSha256,
    cleanupRemote: async () => {
      removeHook?.();
      await cleanupRemote();
    },
  };
};

/** 通过 SSH 查询远端暂存挂载点剩余磁盘空间 (`df -Pk`) */
export const probeRemoteStagingDiskSpace = async (opts: {
  sshBin: string;
  sshBase: readonly string[];
  targetHost: string;
  minFreeMb: number;
  estimatedBytes: number;
  cleanup?: CleanupManager;
}): Promise<DiskSpaceCheck | null> => {
  const res = await spawnChecked({
    bin: opts.sshBin,
    args: [
      ...opts.sshBase,
      '--',
      opts.targetHost,
      'df -Pk "${TMPDIR:-/tmp}" | awk \'NR==2 {print $4}\'',
    ],
    timeoutMs: 15_000,
    cleanup: opts.cleanup,
  }).catch(() => null);
  if (!res || res.code !== 0) return null;
  const availKb = Number(res.stdout.trim().split(/\s+/)[0]);
  if (!Number.isFinite(availKb) || availKb < 0) return null;
  const availableBytes = availKb * 1024;
  const requiredBytes =
    Math.max(0, opts.minFreeMb) * 1024 * 1024 +
    Math.max(0, Math.ceil(opts.estimatedBytes));
  return {
    location: 'remote-staging',
    pathOrLabel: `${opts.targetHost}:/tmp`,
    availableBytes,
    requiredBytes,
    sufficient:
      opts.minFreeMb <= 0 && opts.estimatedBytes <= 0
        ? true
        : availableBytes >= requiredBytes,
  };
};
