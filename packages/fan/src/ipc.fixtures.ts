/**
 * 本地守护 Unix Domain Socket IPC 与原生 C 测试夹具 (仅测试使用, 不进公开 API 产物):
 * 在 macOS 上用系统 clang 编译 `native/tests/test_harness.c` (仅测试期开启 `-DFAN_TEST_BUILD`,
 * 生产 `fan-helper` 二进制零测试桩), 零 Python 依赖驱动真实 `fan-helper ipc-client` 与 `ipc.c` 服务端。
 */
import { type ChildProcess, spawn, spawnSync } from 'node:child_process';
import {
  closeSync,
  existsSync,
  mkdtempSync,
  openSync,
  readFileSync,
  realpathSync,
  rmSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { createMacOsDaemonIpc } from './ipc.ts';
import { resolveNativeHelperPath } from './native-helper.ts';
import type { FanInfo } from './types.ts';

const NATIVE_DIR = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '..',
  'native',
);

const NATIVE_C_MODULES = [
  'json_mini.c',
  'smc.c',
  'state_fs.c',
  'thermal.c',
  'ipc.c',
  'daemon.c',
] as const;

let cachedHarnessBin: string | null | undefined;
let cachedHarnessDir: string | null = null;

/** 在 macOS 上按需编译原生 C 测试驱动 (`-DFAN_TEST_BUILD -Wall -Wextra -Werror -fsanitize=address,undefined`), 非 macOS 返回 `null` */
export function resolveNativeTestHarness(): string | null {
  if (cachedHarnessBin !== undefined) return cachedHarnessBin;
  if (process.platform !== 'darwin') {
    cachedHarnessBin = null;
    return null;
  }
  const probe = spawnSync('clang', ['--version'], {
    stdio: 'ignore',
    timeout: 20_000,
  });
  if (probe.error !== undefined || probe.status !== 0) {
    cachedHarnessBin = null;
    return null;
  }
  const buildDir = mkdtempSync(join(tmpdir(), 'fan-native-harness-'));
  const binPath = join(buildDir, 'fan-test-harness');
  const sources = [
    ...NATIVE_C_MODULES.map((f) => join(NATIVE_DIR, f)),
    join(NATIVE_DIR, 'tests', 'test_harness.c'),
  ];
  const cc = spawnSync(
    'clang',
    [
      '-std=c11',
      '-O1',
      '-g',
      '-fno-omit-frame-pointer',
      '-fsanitize=address,undefined',
      '-Wall',
      '-Wextra',
      '-Werror',
      '-DFAN_TEST_BUILD',
      ...sources,
      '-framework',
      'IOKit',
      '-framework',
      'CoreFoundation',
      '-lpthread',
      '-o',
      binPath,
    ],
    { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], timeout: 60_000 },
  );
  if (cc.error !== undefined || cc.status !== 0) {
    rmSync(buildDir, { recursive: true, force: true });
    throw new Error(
      `编译原生 C 测试驱动失败: ${cc.error?.message ?? cc.stderr}`,
    );
  }
  cachedHarnessDir = buildDir;
  cachedHarnessBin = binPath;
  process.once('exit', () => {
    if (cachedHarnessDir !== null) {
      try {
        rmSync(cachedHarnessDir, { recursive: true, force: true });
      } catch {
        // ignore cleanup errors at exit
      }
    }
  });
  return cachedHarnessBin;
}

export const DUAL_IPC_FANS: readonly FanInfo[] = [
  {
    index: 0,
    actualRpm: 1350,
    targetRpm: 1350,
    minRpm: 1350,
    maxRpm: 6250,
    mode: 'auto',
    percent: 0,
  },
  {
    index: 1,
    actualRpm: 1350,
    targetRpm: 1350,
    minRpm: 1350,
    maxRpm: 6750,
    mode: 'auto',
    percent: 0,
  },
];

export interface FakeDaemonTrace {
  writes: number;
  detached: number[];
  fans: Record<string, { mode: string; target: number }>;
}

export interface LiveFakeDaemon {
  dir: string;
  socketPath: string;
  statePath: string;
  tracePath: string;
  proc: ChildProcess;
  killHard: () => void;
  readTrace: () => FakeDaemonTrace;
}

export interface IpcTestSandbox {
  makeShortTempDir: () => string;
  startFakeIpcDaemon: (options: {
    dir: string;
    socketPath: string;
    statePath: string;
    rejectPeer?: boolean;
    tempC?: number;
  }) => LiveFakeDaemon;
  sendRawSocketPayload: (
    socketPath: string,
    rawText: string,
  ) => Record<string, unknown>;
  cleanup: () => void;
}

export function createIpcTestSandbox(
  harnessBin: string | null,
): IpcTestSandbox {
  const tempDirs: string[] = [];
  const liveProcs: ChildProcess[] = [];

  function makeShortTempDir(): string {
    const baseDir = existsSync('/tmp')
      ? realpathSync('/tmp')
      : realpathSync(tmpdir());
    const dir = mkdtempSync(join(baseDir, 'fi-'));
    tempDirs.push(dir);
    return dir;
  }

  function startFakeIpcDaemon(options: {
    dir: string;
    socketPath: string;
    statePath: string;
    rejectPeer?: boolean;
    tempC?: number;
  }): LiveFakeDaemon {
    const tracePath = join(options.dir, 'daemon-trace.json');
    const stderrPath = join(options.dir, 'daemon-stderr.log');
    const stderrFd = openSync(stderrPath, 'w');
    let proc: ChildProcess;
    try {
      proc = spawn(
        harnessBin!,
        [
          'mock-ipc',
          options.socketPath,
          options.statePath,
          tracePath,
          options.rejectPeer === true ? '1' : '0',
        ],
        {
          stdio: ['ignore', 'ignore', stderrFd],
          env:
            options.tempC !== undefined
              ? { ...process.env, FAN_MOCK_IPC_TEMP_C: String(options.tempC) }
              : process.env,
        },
      );
    } finally {
      closeSync(stderrFd);
    }
    liveProcs.push(proc);

    const readStderrDiag = (): string => {
      try {
        const text = readFileSync(stderrPath, 'utf8').trim();
        return text !== '' ? ` | stderr=${text}` : '';
      } catch {
        return '';
      }
    };

    if (options.rejectPeer !== true) {
      const probe = createMacOsDaemonIpc({
        socketPath: options.socketPath,
        platform: 'darwin',
        helperBin: resolveNativeHelperPath(),
        requireRootSocket: false,
        pingTimeoutMs: 5_000,
      });
      if (!probe.waitReady(15_000)) {
        throw new Error(
          `Fake IPC daemon failed to start at ${options.socketPath} (exit=${String(proc.exitCode)}, signal=${String(proc.signalCode)})${readStderrDiag()}`,
        );
      }
    } else {
      const deadline = Date.now() + 15_000;
      const waitBuf = new Int32Array(new SharedArrayBuffer(4));
      while (!existsSync(options.socketPath) && Date.now() < deadline) {
        Atomics.wait(waitBuf, 0, 0, 25);
      }
      if (!existsSync(options.socketPath)) {
        throw new Error(
          `Reject-peer IPC daemon socket missing: ${options.socketPath} (exit=${String(proc.exitCode)})${readStderrDiag()}`,
        );
      }
    }

    return {
      dir: options.dir,
      socketPath: options.socketPath,
      statePath: options.statePath,
      tracePath,
      proc,
      killHard: () => {
        try {
          proc.kill('SIGKILL');
        } catch {
          // ignore
        }
      },
      readTrace: () =>
        JSON.parse(readFileSync(tracePath, 'utf8')) as FakeDaemonTrace,
    };
  }

  function sendRawSocketPayload(
    socketPath: string,
    rawText: string,
  ): Record<string, unknown> {
    const res = spawnSync(harnessBin!, ['raw-client', socketPath, rawText], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 20_000,
    });
    if (res.status !== 0) {
      throw new Error(`raw socket client failed: ${res.stderr}`);
    }
    return JSON.parse(res.stdout.trim()) as Record<string, unknown>;
  }

  function cleanup(): void {
    for (const proc of liveProcs.splice(0)) {
      try {
        proc.kill('SIGKILL');
      } catch {
        // ignore
      }
    }
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  }

  return {
    makeShortTempDir,
    startFakeIpcDaemon,
    sendRawSocketPayload,
    cleanup,
  };
}
