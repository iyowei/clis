/**
 * 工具链后端共享类型、JSON 标记提取、`ssh` 参数构造与 `--post-backup` (`make backup`) 执行器。
 */
import { homedir } from 'node:os';
import { join, posix } from 'node:path';

import { type CoddLocale, loc } from './locale.ts';
import {
  type CleanupManager,
  resolveAbsoluteBinary,
  resolveSshBinary,
  wrapRedactedError,
} from './migrate-exec.ts';
import { spawnChecked } from './migrate-io.ts';
import {
  type DiskSpaceCheck,
  MigrateError,
  type MigrateToolsInfo,
  type ResolvedCoddMigrationTarget,
} from './migrate-types.ts';
import { redactMongoUris } from './migrate-uri.ts';
import type { ParsedSshTarget } from './types.ts';

const TOOL_VERSION_RE =
  /(?:version:?\s*|v?)(\d+\.\d+\.\d+(?:[-+][A-Za-z0-9.-]+)?)/i;
export const SAFE_REMOTE_DIR_RE = /^(?:~\/|\/)[A-Za-z0-9._/@+-]+$/;

export interface MongoshExecRequest {
  uri: string;
  script: string;
  secrets: readonly string[];
  timeoutMs?: number;
  side: 'source' | 'target';
}

export interface DumpExecRequest {
  uri: string;
  fromDb?: string;
  archivePath: string;
  oplog?: boolean;
  secrets: readonly string[];
  timeoutMs?: number;
}

export interface RestoreExecRequest {
  uri: string;
  archivePath: string;
  gzipped: boolean;
  nsArgs: readonly string[];
  drop?: boolean;
  noIndexRestore?: boolean;
  oplogReplay?: boolean;
  secrets: readonly string[];
  timeoutMs?: number;
}

export interface StreamExecRequest {
  sourceUri: string;
  targetUri: string;
  fromDb?: string;
  oplog?: boolean;
  nsArgs: readonly string[];
  drop?: boolean;
  noIndexRestore?: boolean;
  oplogReplay?: boolean;
  secrets: readonly string[];
}

export interface RemoteDumpResult {
  remotePath: string;
  sizeBytes: number;
  sha256: string;
  stderr: string;
  cleanupRemote: () => Promise<void>;
}

export interface ToolBackend {
  readonly info: MigrateToolsInfo;
  readonly requiresRemoteArchiveTransfer: boolean;
  runMongoshJson: <T>(req: MongoshExecRequest) => Promise<T>;
  runMongodump: (req: DumpExecRequest) => Promise<{ stderr: string }>;
  runMongodumpRemote?: (
    req: Omit<DumpExecRequest, 'archivePath'>,
  ) => Promise<RemoteDumpResult>;
  runMongorestore: (req: RestoreExecRequest) => Promise<{ stderr: string }>;
  runStreamDumpRestore: (req: StreamExecRequest) => Promise<{
    bytesStreamed: number;
    sha256: string;
    restoreStderr: string;
  }>;
  checkRemoteStagingDiskSpace?: (opts: {
    minFreeMb: number;
    estimatedBytes: number;
  }) => Promise<DiskSpaceCheck | null>;
  transferArchiveToRemote?: (opts: {
    localPath: string;
    expectedSha256: string;
  }) => Promise<{
    remotePath: string;
    remoteSha256: string;
    cleanupRemote: () => Promise<void>;
  }>;
  runPostBackup?: (coddTarget: ResolvedCoddMigrationTarget) => Promise<string>;
}

export const parseToolVersionText = (text: string): string | undefined => {
  const firstLine = text.split(/\r?\n/)[0]?.trim() ?? '';
  const m = TOOL_VERSION_RE.exec(firstLine) ?? TOOL_VERSION_RE.exec(text);
  return m?.[1];
};

export const buildSshBaseArgs = (parsedSsh: ParsedSshTarget): string[] => {
  const args = [
    '-T',
    '-o',
    'BatchMode=yes',
    '-o',
    'ConnectTimeout=15',
    '-o',
    'ServerAliveInterval=30',
    '-o',
    'ServerAliveCountMax=3',
  ];
  if (parsedSsh.port !== undefined) args.push('-p', String(parsedSsh.port));
  if (parsedSsh.identityFile !== undefined) {
    args.push('-i', parsedSsh.identityFile);
  }
  return args;
};

export const extractJsonMarkerOutput = <T>(
  stdout: string,
  stderr: string,
  secrets: readonly string[],
  locale?: CoddLocale,
): T => {
  const marker = '__CODD_MIGRATE_JSON__:';
  const lines = stdout.split(/\r?\n/);
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    const line = lines[i]!;
    const idx = line.indexOf(marker);
    if (idx !== -1) {
      const payload = line.slice(idx + marker.length).trim();
      try {
        return JSON.parse(payload) as T;
      } catch (err) {
        const detail = err instanceof Error ? err.message : String(err);
        throw new MigrateError(
          'MIGRATE_ERROR',
          loc(
            locale,
            `解析 mongosh JSON 探测结果失败: ${detail}`,
            `Failed to parse mongosh JSON output: ${detail}`,
          ),
        );
      }
    }
  }
  throw wrapRedactedError(
    'MIGRATE_ERROR',
    loc(
      locale,
      'mongosh 未返回结构化探测结果',
      'mongosh returned no structured probe output',
    ),
    stderr || stdout,
    secrets,
    locale,
  );
};

export const runPostBackupHelper = async (
  coddTarget: ResolvedCoddMigrationTarget,
  cleanup: CleanupManager | undefined,
  locale?: CoddLocale,
  sshBinOverride?: string,
): Promise<string> => {
  if (!coddTarget.stackDir || !SAFE_REMOTE_DIR_RE.test(coddTarget.stackDir)) {
    throw new MigrateError(
      'POST_BACKUP_FAILED',
      loc(
        locale,
        `目标栈目录非法或缺失, 无法执行 --post-backup: ${String(coddTarget.stackDir)}`,
        `Invalid or missing target stackDir for --post-backup: ${String(coddTarget.stackDir)}`,
      ),
    );
  }

  const backupSecrets = [
    coddTarget.rootPassword,
    ...Object.values(coddTarget.apps)
      .map((a) => a.password)
      .filter((p): p is string => typeof p === 'string' && p.length > 0),
  ];

  if (coddTarget.sshTarget) {
    const sshBin = sshBinOverride ?? resolveSshBinary();
    if (sshBin === null) {
      throw new MigrateError(
        'POST_BACKUP_FAILED',
        loc(locale, '未找到 ssh 可执行文件', 'ssh executable not found'),
      );
    }
    const extraPathDirs: string[] = [];
    if (
      coddTarget.podmanBin &&
      coddTarget.podmanBin.startsWith('/') &&
      SAFE_REMOTE_DIR_RE.test(coddTarget.podmanBin)
    ) {
      const podmanDir = posix.dirname(coddTarget.podmanBin);
      if (podmanDir && podmanDir !== '/') extraPathDirs.push(podmanDir);
    }
    for (const d of ['/opt/homebrew/bin', '/usr/local/bin']) {
      if (!extraPathDirs.includes(d)) extraPathDirs.push(d);
    }
    const remotePathEnv = `PATH="${extraPathDirs.join(':')}:$HOME/.local/bin:$PATH"`;
    const res = await spawnChecked({
      bin: sshBin,
      args: [
        ...buildSshBaseArgs(coddTarget.sshTarget),
        '--',
        coddTarget.sshTarget.target,
        remotePathEnv,
        'make',
        '-C',
        coddTarget.stackDir,
        'backup',
      ],
      timeoutMs: 10 * 60 * 1000,
      cleanup,
    });
    if (res.cancelled) {
      throw new MigrateError(
        'CANCELLED',
        loc(locale, '迁移已取消', 'Migration cancelled'),
      );
    }
    if (res.code !== 0) {
      const detail = [res.stderr.trim(), res.stdout.trim()]
        .filter(Boolean)
        .join('\n');
      throw wrapRedactedError(
        'POST_BACKUP_FAILED',
        loc(locale, '远端 make backup 失败', 'Remote make backup failed'),
        detail,
        backupSecrets,
        locale,
      );
    }
    return redactMongoUris(res.stdout.trim(), backupSecrets);
  }

  const makeBin = resolveAbsoluteBinary(
    'make',
    [
      '/Library/Developer/CommandLineTools/usr/bin/make',
      '/usr/bin/make',
      '/opt/homebrew/bin/gmake',
      '/usr/local/bin/make',
    ],
    process.platform,
  );
  if (makeBin === null) {
    throw new MigrateError(
      'POST_BACKUP_FAILED',
      loc(
        locale,
        '未找到本机 make 可执行文件',
        'Local make executable not found',
      ),
    );
  }
  const localStackDir = coddTarget.stackDir.startsWith('~/')
    ? join(homedir(), coddTarget.stackDir.slice(2))
    : coddTarget.stackDir;
  const res = await spawnChecked({
    bin: makeBin,
    args: ['-C', localStackDir, 'backup'],
    timeoutMs: 10 * 60 * 1000,
    cleanup,
  });
  if (res.cancelled) {
    throw new MigrateError(
      'CANCELLED',
      loc(locale, '迁移已取消', 'Migration cancelled'),
    );
  }
  if (res.code !== 0) {
    const detail = [res.stderr.trim(), res.stdout.trim()]
      .filter(Boolean)
      .join('\n');
    throw wrapRedactedError(
      'POST_BACKUP_FAILED',
      loc(locale, '本机 make backup 失败', 'Local make backup failed'),
      detail,
      backupSecrets,
      locale,
    );
  }
  return redactMongoUris(res.stdout.trim(), backupSecrets);
};
