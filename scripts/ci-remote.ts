/**
 * 跨主机真机 CI 预演入口 (按需通过 SSH 把当前工作区快照同步到真实 Windows / Linux / macOS
 * 主机执行 `bun install --frozen-lockfile` + `bun scripts/ci.ts`, 在推送前消除单机 OS 物理盲区)。
 *
 * 设计原则:
 * - 不写入个人主机名, 主机别名由 `--host` 或环境变量 `REMOTE_CI_HOSTS` 注入;
 * - 传输当前干净文件集 (tracked + untracked 非忽略文件, 剔除 node_modules / dist / .turbo / assets),
 *   并在远端保留 `node_modules` 与 `.turbo` 缓存 (其余旧文件全清防删档残留);
 * - 先探测远端 OS 与 Bun/Node/Git/tar 版本, 缺工具链或主机离线时立刻清晰报错, 绝不静默假绿。
 *
 * 用法: bun scripts/ci-remote.ts --host <ssh-host> [--host <ssh-host>] [选项]
 */
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';

import {
  type ExpectedToolchain,
  REMOTE_HELP_TEXT,
  type RemoteCliOptions,
  type RemoteOs,
  type RemoteProbe,
  buildPosixPrepScript,
  buildPosixProbeScript,
  buildPosixRunScript,
  buildWindowsPrepScript,
  buildWindowsProbeScript,
  buildWindowsRunScript,
  checkRemoteToolchain,
  encodePowerShellCommand,
  parseExpectedToolchain,
  parseProbeOutput,
  parseRemoteArgs,
  quotePosixArg,
  resolveCiArgsForMode,
  resolveDefaultRemoteDir,
} from './lib/ci-remote-core.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';
import { REPO_ROOT } from './lint-doc-shared.ts';

interface HostRunSummary {
  host: string;
  os: RemoteOs | 'unknown';
  ok: boolean;
  durationSec: number;
  detail: string;
}

const PROBE_TIMEOUT_MS = 20_000;
const SYNC_TIMEOUT_MS = 180_000;
const CI_TIMEOUT_MS = 25 * 60 * 1000;

function baseSshArgs(timeoutSec: number): string[] {
  return [
    '-o',
    'BatchMode=yes',
    '-o',
    `ConnectTimeout=${String(timeoutSec)}`,
    '-o',
    'ServerAliveInterval=30',
  ];
}

function runSshCapture(
  host: string,
  remoteCmd: string,
  timeoutSec: number,
  timeoutMs: number = PROBE_TIMEOUT_MS,
  stdinBytes?: Buffer,
) {
  return spawnSync('ssh', [...baseSshArgs(timeoutSec), '--', host, remoteCmd], {
    input: stdinBytes,
    encoding: 'utf8',
    timeout: timeoutMs,
    stdio:
      stdinBytes === undefined
        ? ['ignore', 'pipe', 'pipe']
        : ['pipe', 'pipe', 'pipe'],
  });
}

function runSshStream(
  host: string,
  remoteCmd: string,
  timeoutSec: number,
  timeoutMs: number,
) {
  return spawnSync('ssh', [...baseSshArgs(timeoutSec), '--', host, remoteCmd], {
    stdio: ['ignore', 'inherit', 'inherit'],
    timeout: timeoutMs,
  });
}

/** 经 SSH 探测远端 OS 与工具链版本 */
function probeRemoteHost(
  host: string,
  osOverride: 'auto' | RemoteOs,
  timeoutSec: number,
): { probe?: RemoteProbe; error?: string } {
  let detectedOs: RemoteOs | null = osOverride === 'auto' ? null : osOverride;

  if (detectedOs === null) {
    const uname = runSshCapture(host, 'uname -s', timeoutSec);
    if (uname.error !== undefined) {
      return { error: `SSH 启动失败: ${uname.error.message}` };
    }
    if (uname.status === 255) {
      return {
        error: `主机不可达或认证失败: ${(uname.stderr ?? '').trim() || 'exit 255'}`,
      };
    }
    const out = (uname.stdout ?? '').trim();
    if (uname.status === 0 && out.includes('Linux')) {
      detectedOs = 'linux';
    } else if (uname.status === 0 && out.includes('Darwin')) {
      detectedOs = 'macos';
    } else if (uname.status === 0 && /(?:MINGW|MSYS|CYGWIN)/i.test(out)) {
      detectedOs = 'windows';
    } else {
      detectedOs = 'windows';
    }
  }

  const probeCmd =
    detectedOs === 'windows'
      ? `pwsh -NoProfile -NonInteractive -EncodedCommand ${encodePowerShellCommand(buildWindowsProbeScript())}`
      : `sh -c ${quotePosixArg(buildPosixProbeScript())}`;

  const res = runSshCapture(host, probeCmd, timeoutSec);
  if (res.error !== undefined) {
    return { error: `远端探测启动失败: ${res.error.message}` };
  }
  if (res.status !== 0) {
    return {
      error: `远端探测失败 (exit ${String(res.status)}): ${(res.stderr ?? res.stdout ?? '').trim()}`,
    };
  }
  const probe = parseProbeOutput(detectedOs, res.stdout ?? '');
  if (probe.homeDir === '') {
    return { error: '无法解析远端家目录 (HOME / USERPROFILE 为空)' };
  }
  return { probe };
}

/** 采集当前工作区干净文件列表 (tracked + untracked 非忽略文件, 剔除 .DS_Store 与已删文件) */
function listWorkspaceSnapshotFiles(repoRoot: string): string[] {
  const listed = spawnSync(
    'git',
    ['ls-files', '-co', '--exclude-standard', '-z'],
    {
      cwd: repoRoot,
      encoding: 'utf8',
      timeout: 30_000,
      stdio: ['ignore', 'pipe', 'pipe'],
    },
  );
  if (listed.error !== undefined || listed.status !== 0) {
    throw new Error(
      `采集工作区文件列表失败: ${listed.error?.message ?? listed.stderr ?? ''}`,
    );
  }
  return (listed.stdout ?? '').split('\0').filter((rel) => {
    if (rel === '') return false;
    if (basename(rel) === '.DS_Store') return false;
    return existsSync(join(repoRoot, rel));
  });
}

/** 打包当前工作区干净文件列表为可跨 OS 解包的 .tar.gz */
function createWorkspaceSnapshot(
  repoRoot: string,
  files: readonly string[],
): {
  tmpDir: string;
  tgzPath: string;
  fileCount: number;
  sizeBytes: number;
} {
  const tmpDir = makeTmpRoot('ci-remote-archive-');
  const listPath = join(tmpDir, 'files.nul');
  const tgzPath = join(tmpDir, 'workspace.tar.gz');
  writeFileSync(listPath, `${files.join('\0')}\0`);

  const packed = spawnSync('tar', ['-czf', tgzPath, '--null', '-T', listPath], {
    cwd: repoRoot,
    encoding: 'utf8',
    timeout: 60_000,
    stdio: ['ignore', 'pipe', 'pipe'],
    env: { ...process.env, COPYFILE_DISABLE: '1' },
  });
  if (packed.error !== undefined || packed.status !== 0) {
    rmSync(tmpDir, { recursive: true, force: true });
    throw new Error(
      `打包工作区快照失败: ${packed.error?.message ?? packed.stderr ?? ''}`,
    );
  }
  const sizeBytes = readFileSync(tgzPath).byteLength;
  return { tmpDir, tgzPath, fileCount: files.length, sizeBytes };
}

function loadExpectedToolchain(repoRoot: string): ExpectedToolchain {
  const pkg = JSON.parse(
    readFileSync(join(repoRoot, 'package.json'), 'utf8'),
  ) as Record<string, unknown>;
  const nvmrcPath = join(repoRoot, '.nvmrc');
  const nvmrcText = existsSync(nvmrcPath)
    ? readFileSync(nvmrcPath, 'utf8')
    : null;
  return parseExpectedToolchain(pkg, nvmrcText);
}

/** 对单台主机执行完整探测、同步与 CI 预演 */
function runOnHost(
  host: string,
  opts: RemoteCliOptions,
  expected: ExpectedToolchain,
  repoName: string,
  tgzBytes: Buffer | null,
  fileCount: number,
): HostRunSummary {
  const started = Date.now();
  const elapsed = (): number => Math.round((Date.now() - started) / 100) / 10;

  process.stdout.write(
    `\n================ [ci:remote] ${host} ================\n`,
  );
  const probed = probeRemoteHost(host, opts.osOverride, opts.connectTimeoutSec);
  if (probed.probe === undefined) {
    process.stderr.write(`✗ ${host}: ${probed.error ?? '探测失败'}\n`);
    return {
      host,
      os: 'unknown',
      ok: false,
      durationSec: elapsed(),
      detail: probed.error ?? '探测失败',
    };
  }

  const probe = probed.probe;
  const remoteDir =
    opts.remoteDir ??
    resolveDefaultRemoteDir(probe.os, probe.homeDir, repoName);
  const ciArgs = resolveCiArgsForMode(opts.mode, probe.os);

  process.stdout.write(
    `OS: ${probe.os} | bun: ${probe.bunVersion ?? '缺失'} | node: ${probe.nodeVersion ?? '缺失'} | git: ${probe.gitVersion ?? '缺失'}\n`,
  );
  process.stdout.write(`远端目录: ${remoteDir}\n`);
  process.stdout.write(`计划命令: bun scripts/ci.ts ${ciArgs.join(' ')}\n`);

  const tc = checkRemoteToolchain(probe, expected);
  for (const warn of tc.warnings) {
    process.stdout.write(`⚠ ${warn}\n`);
  }
  if (!tc.ok) {
    for (const err of tc.errors) process.stderr.write(`✗ ${err}\n`);
    return {
      host,
      os: probe.os,
      ok: false,
      durationSec: elapsed(),
      detail: tc.errors.join('; '),
    };
  }

  if (opts.dryRun) {
    process.stdout.write(
      `✓ [dry-run] 探测与工具链校验通过 (计划同步 ${fileCount} 个文件)\n`,
    );
    return {
      host,
      os: probe.os,
      ok: true,
      durationSec: elapsed(),
      detail: 'dry-run ok',
    };
  }

  // 1. 预备远端目录 (保留 node_modules 与 .turbo)
  const prepCmd =
    probe.os === 'windows'
      ? `pwsh -NoProfile -NonInteractive -EncodedCommand ${encodePowerShellCommand(buildWindowsPrepScript(remoteDir, opts.clean))}`
      : `sh -c ${quotePosixArg(buildPosixPrepScript(remoteDir, opts.clean))}`;
  const prep = runSshCapture(
    host,
    prepCmd,
    opts.connectTimeoutSec,
    SYNC_TIMEOUT_MS,
  );
  if (prep.error !== undefined || prep.status !== 0) {
    const msg = `预备远端目录失败: ${prep.error?.message ?? (prep.stderr || prep.stdout || '').trim()}`;
    process.stderr.write(`✗ ${msg}\n`);
    return {
      host,
      os: probe.os,
      ok: false,
      durationSec: elapsed(),
      detail: msg,
    };
  }

  // 2. 流式解包工作区快照
  process.stdout.write(`同步快照 (${fileCount} 个文件)...\n`);
  const extractCmd =
    probe.os === 'windows'
      ? `tar -xzf - -C "${remoteDir}"`
      : `tar -xzf - -C ${quotePosixArg(remoteDir)}`;
  const extract = runSshCapture(
    host,
    extractCmd,
    opts.connectTimeoutSec,
    SYNC_TIMEOUT_MS,
    tgzBytes!,
  );
  if (extract.error !== undefined || extract.status !== 0) {
    const msg = `同步快照解包失败: ${extract.error?.message ?? (extract.stderr || extract.stdout || '').trim()}`;
    process.stderr.write(`✗ ${msg}\n`);
    return {
      host,
      os: probe.os,
      ok: false,
      durationSec: elapsed(),
      detail: msg,
    };
  }

  // 3. 流式执行远端安装与 scripts/ci.ts
  const runCmd =
    probe.os === 'windows'
      ? `pwsh -NoProfile -NonInteractive -EncodedCommand ${encodePowerShellCommand(buildWindowsRunScript(remoteDir, ciArgs, opts.skipInstall))}`
      : `sh -c ${quotePosixArg(buildPosixRunScript(remoteDir, ciArgs, opts.skipInstall))}`;
  const run = runSshStream(host, runCmd, opts.connectTimeoutSec, CI_TIMEOUT_MS);
  if (run.error !== undefined || run.status !== 0) {
    const msg =
      run.error !== undefined
        ? `远端 CI 启动失败: ${run.error.message}`
        : `远端 CI 失败 (exit ${String(run.status)})`;
    process.stderr.write(`✗ ${host}: ${msg}\n`);
    return {
      host,
      os: probe.os,
      ok: false,
      durationSec: elapsed(),
      detail: msg,
    };
  }

  process.stdout.write(
    `✓ ${host} (${probe.os}) 真机预演全绿 (${elapsed()}s)\n`,
  );
  return {
    host,
    os: probe.os,
    ok: true,
    durationSec: elapsed(),
    detail: `bun scripts/ci.ts ${ciArgs.join(' ')}`,
  };
}

function main(): void {
  let opts: RemoteCliOptions;
  try {
    opts = parseRemoteArgs(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(
      `${error instanceof Error ? error.message : String(error)}\n\n${REMOTE_HELP_TEXT}\n`,
    );
    process.exitCode = 2;
    return;
  }

  if (opts.help) {
    process.stdout.write(`${REMOTE_HELP_TEXT}\n`);
    return;
  }

  const expected = loadExpectedToolchain(REPO_ROOT);
  const repoName = basename(REPO_ROOT);
  const files = listWorkspaceSnapshotFiles(REPO_ROOT);
  let snapshot: ReturnType<typeof createWorkspaceSnapshot> | null = null;
  let tgzBytes: Buffer | null = null;

  try {
    if (!opts.dryRun) {
      snapshot = createWorkspaceSnapshot(REPO_ROOT, files);
      tgzBytes = readFileSync(snapshot.tgzPath);
      const mb = (snapshot.sizeBytes / (1024 * 1024)).toFixed(2);
      process.stdout.write(
        `已打包本地工作区快照: ${snapshot.fileCount} 个文件 (${mb} MB)\n`,
      );
    }

    const summaries: HostRunSummary[] = [];
    for (const host of opts.hosts) {
      summaries.push(
        runOnHost(host, opts, expected, repoName, tgzBytes, files.length),
      );
    }

    process.stdout.write(
      '\n================ [ci:remote] 汇总 ================\n',
    );
    for (const item of summaries) {
      const icon = item.ok ? '✓' : '✗';
      process.stdout.write(
        `  ${icon} ${item.host} (${item.os}) — ${item.durationSec}s — ${item.detail}\n`,
      );
    }
    if (summaries.some((s) => !s.ok)) process.exitCode = 1;
  } finally {
    if (snapshot !== null) {
      rmSync(snapshot.tmpDir, {
        recursive: true,
        force: true,
        maxRetries: 5,
        retryDelay: 100,
      });
    }
  }
}

if (import.meta.main) main();
